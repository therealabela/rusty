//! GPU-driven terrain. The GPU works out which block faces can be seen and writes its own draw list.
//!
//! Phase one draws the faces that were visible last frame. Their depth is shrunk into a small
//! "how far can you see through here" pyramid, every cluster and then every face is tested against
//! it, and phase two draws the faces that turned out visible but were not in phase one. A face is
//! only ever skipped when this very frame's depth proves it is covered, so nothing pops in late.
use crate::encoder::size2;
use crate::probe::{Probe, Verdict};
use crate::{Dev, Obj};
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::*;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ptr::NonNull;

type Buf = ProtocolObject<dyn MTLBuffer>;
type Pso = Obj<dyn MTLComputePipelineState>;

/// For the rounding of corners to the GPU's grid.
const SLACK: f32 = 1.0 / 64.0;
/// Vertices in a cluster: 32 faces of 4.
const CLUSTER: u64 = 128;
/// Below this many triangles the tests cost more than they save.
const WORTH_IT: u64 = 60_000;
/// Hidden water and cloud faces it takes to make up for looking for them, with some room to spare. Measured on an M2:
/// looking costs about 0.04 ms, and drawing 17,000 hidden faces does too.
const LATE_PAYS: u64 = 25_000;
/// Frames that can be on the GPU or being built at once, plus one that is surely finished.
const SLOTS: usize = 3;

#[repr(C)]
struct Group {
    at: [f32; 3],
    camera: u32,
    clusters: u32,
    /// Two bits for each start.
    starts: u32,
    boxes: u64,
    small: u64,
    seen: u64,
}
#[repr(C)]
struct Job {
    group: u32,
    cluster: u32,
    mask: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Params {
    screen: [f32; 2],
    jobs: u32,
    groups: u32,
    block: u32,
    /// How many pixels a corner may be off from where the culler puts it.
    slack: f32,
}

/// How a chunk vertex is laid out, in words. The first five are always Sodium's.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Layout {
    pub words: u32,
    /// Where a shader pack's number for the block is, or 0.
    pub id: u32,
}
impl Layout {
    pub const PLAIN: Layout = Layout { words: 5, id: 0 };
}

/// Works out the camera of a shader pack, whose settings are in a block of its own making.
pub struct Lens {
    pso: Pso,
    /// Without it, nothing drawn with this shader is culled.
    pub probe: Option<Probe>,
    slack: f32,
}
impl Lens {
    /// None if this is not a pack's chunk shader, or one that is not understood.
    pub fn new(dev: &Dev, vs: &str) -> Option<Lens> {
        if !vs.contains("of_RegionOffset") || !vs.contains(".of_ModelViewProjectionMatrix * ") {
            return None;
        }
        let from = vs.find("struct OfGlobals\n{")?;
        let block = &vs[from..from + vs[from..].find("};")? + 2];
        let src = format!(
            "#include <metal_stdlib>\nusing namespace metal;\n{block}\n
            kernel void lens(constant OfGlobals &g [[buffer(0)]], device float4x4 *out [[buffer(1)]]) {{
                float4x4 m = g.of_ModelViewProjectionMatrix;
                for (uint i = 0; i < 4; i++) m[i].z = g.of_DepthConv.x * m[i].z + g.of_DepthConv.y * m[i].w;
                out[0] = m;
                out[1] = float4x4(1.0);
            }}"
        );
        let lib = dev.newLibraryWithSource_options_error(&NSString::from_str(&src), None).ok()?;
        let pso = dev.newComputePipelineStateWithFunction_error(&*lib.newFunctionWithName(&NSString::from_str("lens"))?).ok()?;
        // Smoothing over several frames shifts the picture by up to half a pixel.
        let slack = if vs.matches("itter").count() > block.matches("itter").count() { 1.0 } else { SLACK };
        Some(Lens { pso, probe: None, slack })
    }
}

/// Where the matrices are that some terrain is drawn with: a buffer, an offset, and how to get them out.
pub type Camera<'a> = ((u64, u64), Option<&'a Lens>);

/// What is known about one of Sodium's vertex buffers.
struct Geometry {
    boxes: Obj<dyn MTLBuffer>,
    small: Obj<dyn MTLBuffer>,
    seen: Obj<dyn MTLBuffer>,
    vertices: u64,
    /// For each of the starts.
    clusters: u64,
    layout: Layout,
    /// Which vertices faces start at, counted in fours. Sodium's own are always 0, with a pack some chunks begin at others.
    starts: Vec<u32>,
    /// One bit per cluster whose box is out of date. It is only redone once something in it is about to be drawn, because
    /// a big buffer can be mostly empty, or full of chunks that are out of view.
    stale: Vec<u64>,
    /// The ones to redo in this frame.
    todo: Vec<u32>,
}

#[derive(Default)]
struct Slot {
    jobs: Option<Obj<dyn MTLBuffer>>,
    groups: Option<Obj<dyn MTLBuffer>>,
    masks: Option<Obj<dyn MTLBuffer>>,
    sums: Option<Obj<dyn MTLBuffer>>,
    args: Option<Obj<dyn MTLBuffer>>,
    list: Option<Obj<dyn MTLBuffer>>,
    alive: Option<Obj<dyn MTLBuffer>>,
    lens: Option<Obj<dyn MTLBuffer>>,
    todo: Option<Obj<dyn MTLBuffer>>,
    /// Groups and faces that went in, to score how much was skipped.
    asked: (usize, u64),
    asked_jobs: u32,
}

#[repr(C)]
struct LateGroup {
    at: [f32; 3],
    kind: u32,
    boxes: u64,
    index: u64,
}
#[repr(C)]
struct LateJob {
    group: u32,
    draw: u32,
    first: u32,
    base: u32,
    n: u32,
    faces: u32,
    cluster: u32,
}
#[repr(C)]
struct Sky {
    draw: u32,
    count: u32,
    screen: [f32; 2],
}

#[derive(Default)]
struct LateSlot {
    jobs: Option<Obj<dyn MTLBuffer>>,
    groups: Option<Obj<dyn MTLBuffer>>,
    args: Option<Obj<dyn MTLBuffer>>,
    asked: (usize, u64),
}

/// Something see-through, drawn after the solid blocks.
pub struct Late<'a> {
    pub what: What,
    /// Index buffer, and whether it holds 16 bit numbers.
    pub index: (u64, bool),
    /// First index, how many, and what to add to each.
    pub draws: Cow<'a, [[i32; 3]]>,
    /// Where the draw is in the frame's words.
    pub word: usize,
}
#[derive(Clone, Copy, PartialEq)]
pub enum What {
    /// Water, ice, glass: the chunk's vertex buffer and its region.
    Water(u64, [f32; 3]),
    /// The cloud settings and the projection, each a buffer and an offset.
    Clouds([(u64, u64); 2]),
}

/// Where a tested draw's arguments are: the first one, how many, and the index buffer they use.
#[derive(Clone, Copy)]
pub struct Drawn {
    pub from: usize,
    pub count: usize,
    pub index: (u64, bool),
}

/// One region's draws in one pass, straight from the command words.
pub struct Batch<'a> {
    pub buffer: u64,
    pub region: [f32; 3],
    pub draws: &'a [[i32; 3]],
    pub layout: Layout,
    /// Which of the frame's cameras it is seen through.
    pub camera: u32,
}

pub struct Culler {
    build: Pso,
    first: Pso,
    next: Pso,
    known: Pso,
    clusters: Pso,
    faces: Pso,
    list: [Pso; 4],
    levels: Vec<Obj<dyn MTLTexture>>,
    size: (u64, u64),
    geometry: HashMap<u64, Geometry>,
    /// Buffers let go of, kept until no frame on the GPU can still be using them.
    trash: Vec<(u64, Geometry)>,
    slots: [Slot; SLOTS],
    frame: u64,
    rest: u32,
    awake: u32,
    groups: Vec<Group>,
    used: Vec<u64>,
    params: Params,
    /// Without a pack there is one camera, and its matrices are ready to use.
    cameras: Vec<((u64, u64), Option<Pso>)>,
    /// The room swaying blocks get.
    sway: f32,
    probed: usize,
    strange: bool,
    /// Of the last scored frame: faces drawn, faces Sodium asked for.
    pub score: (u64, u64),
    pub plan_ns: u64,
    /// The parts that are switched on.
    pub solid: bool,
    pub water: bool,
    pub clouds: bool,
    late: [Pso; 2],
    /// Clouds to test: the two buffers they need, and which draw they are.
    skies: Vec<([(u64, u64); 2], u32, u32)>,
    late_slots: [LateSlot; SLOTS],
    late_params: Params,
    late_globals: (u64, u64),
    /// Solid blocks are being culled this frame.
    active: bool,
    /// Vertex buffers with water in them, and where in the frame's words each tested draw is.
    late_boxes: Vec<u64>,
    late_words: Vec<(usize, Drawn)>,
    /// Buffers the late test reads.
    late_used: Vec<u64>,
    late_rest: u32,
    /// Off: test every frame, worth it or not. For checking that the picture stays right.
    pub late_tries: bool,
    /// Of the last scored frame: see-through faces drawn, and asked for.
    pub late_score: (u64, u64),
    /// Clusters that passed the box test, clusters tested.
    pub clusters_seen: (u32, u32),
}

impl Geometry {
    fn new(dev: &Dev, vertices: &Buf, layout: Layout, starts: Vec<u32>) -> Geometry {
        let count = vertices.length() as u64 / (layout.words as u64 * 4);
        let clusters = count.div_ceil(CLUSTER);
        let make = |n: u64| dev.newBufferWithLength_options(n as usize, MTLResourceOptions::StorageModePrivate).expect("out of GPU memory");
        let all = clusters * starts.len() as u64;
        Geometry { boxes: make(all * 32), small: make(all * 32 * 8), seen: make(all * 4), vertices: count, clusters, layout, starts, stale: vec![u64::MAX; all.div_ceil(64) as usize], todo: vec![] }
    }

    /// Something in these clusters changed.
    fn mark(&mut self, from: u64, to: u64) {
        let to = to.min(self.clusters);
        for set in 0..self.starts.len() as u64 {
            for (word, bits) in words(set * self.clusters + from, set * self.clusters + to) {
                self.stale[word] |= bits;
            }
        }
    }

    /// These clusters are about to be tested. Here they are counted through all the sets.
    fn need(&mut self, from: u32, to: u32) {
        for (word, bits) in words(from as u64, to as u64) {
            let mut old = self.stale[word] & bits;
            self.stale[word] &= !bits;
            while old != 0 {
                self.todo.push(word as u32 * 64 + old.trailing_zeros());
                old &= old - 1;
            }
        }
    }

    fn packed_starts(&self) -> u32 {
        self.starts.iter().enumerate().map(|(i, s)| s << (i * 2)).sum()
    }
}

/// The 64 bit words that hold the bits from one number up to another, each with a mask of the ones in it.
fn words(from: u64, to: u64) -> impl Iterator<Item = (usize, u64)> {
    let last = if to > from { to.div_ceil(64) } else { from / 64 };
    (from / 64..last).map(move |w| {
        let (a, b) = (from.max(w * 64) - w * 64, to.min(w * 64 + 64) - w * 64);
        (w as usize, (u64::MAX >> (64 - (b - a))) << a)
    })
}

fn room(dev: &Dev, slot: &mut Option<Obj<dyn MTLBuffer>>, bytes: usize, mode: MTLResourceOptions) -> Obj<dyn MTLBuffer> {
    if slot.as_ref().is_none_or(|b| b.length() < bytes) {
        *slot = Some(dev.newBufferWithLength_options((bytes * 5 / 4).max(4096), mode).expect("out of GPU memory"));
    }
    slot.clone().unwrap()
}

fn line(n: usize) -> MTLSize {
    MTLSize { width: n, height: 1, depth: 1 }
}

impl Culler {
    pub fn new(dev: &Dev) -> Result<Self, String> {
        let mut src = include_str!("cull.metal").to_string();
        if let Ok(t) = std::env::var("RUSTY_TEST") {
            for (from, to) in t.split(';').filter_map(|r| r.split_once("=>")) {
                assert!(src.contains(from), "{from}");
                src = src.replace(from, to);
            }
        }
        let opts = MTLCompileOptions::new();
        opts.setLanguageVersion(MTLLanguageVersion::Version3_0);
        let lib = dev
            .newLibraryWithSource_options_error(&NSString::from_str(&src), Some(&opts))
            .map_err(|e| e.localizedDescription().to_string())?;
        let make = |name: &str| {
            let f = lib.newFunctionWithName(&NSString::from_str(name)).ok_or("missing kernel")?;
            dev.newComputePipelineStateWithFunction_error(&f).map_err(|e| e.localizedDescription().to_string())
        };
        let faces = make("pick_faces")?;
        if faces.threadExecutionWidth() != 32 {
            return Err("this GPU does not run 32 threads side by side".into());
        }
        Ok(Culler {
            build: make("build_boxes")?,
            first: make("shrink_depth")?,
            next: make("shrink")?,
            known: make("pick_known")?,
            clusters: make("pick_clusters")?,
            faces,
            list: [make("add_up")?, make("line_up")?, make("write_list")?, make("finish_args")?],
            levels: vec![],
            size: (0, 0),
            geometry: HashMap::new(),
            trash: vec![],
            slots: Default::default(),
            frame: 0,
            rest: 0,
            awake: 0,
            groups: vec![],
            used: vec![],
            params: Params::default(),
            cameras: vec![],
            sway: 0.0,
            probed: 0,
            strange: false,
            score: (0, 0),
            plan_ns: 0,
            solid: true,
            water: false,
            clouds: false,
            late: [make("pick_late")?, make("pick_clouds")?],
            skies: vec![],
            late_slots: Default::default(),
            late_params: Params::default(),
            late_globals: (0, 0),
            late_used: vec![],
            active: false,
            late_boxes: vec![],
            late_words: vec![],
            late_score: (0, 0),
            late_rest: 0,
            late_tries: std::env::var_os("RUSTY_VERIFY").is_none(),
            clusters_seen: (0, 0),
        })
    }

    /// Something wrote to a buffer. Only matters if chunks live in it.
    pub fn wrote(&mut self, buffer: u64, at: u64, len: u64) {
        if let Some(g) = self.geometry.get_mut(&buffer) {
            let bytes = g.layout.words as u64 * 4 * CLUSTER;
            // A cluster can hang over the end of its place by three vertices.
            let over = 3 * 4 * g.layout.words as u64;
            g.mark(at.saturating_sub(over) / bytes, (at + len).div_ceil(bytes));
        }
    }

    pub fn released(&mut self, buffer: u64) {
        if let Some(g) = self.geometry.remove(&buffer) {
            self.trash.push((self.frame, g));
        }
    }

    /// Lays out this frame's work. False means: just draw everything the plain way.
    pub fn plan(&mut self, dev: &Dev, batches: &[Batch], cameras: &[Camera], screen: (u64, u64)) -> bool {
        self.used.clear();
        self.groups.clear();
        self.frame += 1;
        let frame = self.frame;
        self.trash.retain(|(f, _)| f + 4 > frame);
        self.active = self.trust(cameras, batches.len()) && self.plan_solid(dev, batches, screen);
        self.cameras = cameras.iter().map(|(at, l)| (*at, l.map(|l| l.pso.clone()))).collect();
        self.params.slack = cameras.iter().filter_map(|c| c.1).fold(SLACK, |s, l| s.max(l.slack));
        self.active
    }

    /// The same for water, glass and clouds. Comes after `plan`, which moves on to the next slot.
    pub fn plan_late(&mut self, dev: &Dev, lates: &[Late], globals: (u64, u64), screen: (u64, u64)) -> bool {
        let slot = &mut self.late_slots[self.frame as usize % SLOTS];
        if let (Some(args), (n, asked)) = (&slot.args, std::mem::take(&mut slot.asked))
            && n > 0
        {
            let a = unsafe { std::slice::from_raw_parts(args.contents().as_ptr() as *const [u32; 5], n) };
            self.late_score = (a.iter().map(|a| a[0] as u64 / 6).sum(), asked);
            // Hidden water and clouds are cheap to draw, so in most views looking for them is a loss. Then it only
            // takes a look every now and then, to notice a cave or a hill in the way.
            if self.late_tries && asked - self.late_score.0 < LATE_PAYS {
                self.late_rest = 120;
            }
        }
        self.late_used.clear();
        self.late_boxes.clear();
        self.late_words.clear();
        self.skies.clear();
        if self.late_rest > 0 {
            self.late_rest -= 1;
            return false;
        }
        // Without solid blocks being culled the shrunken depth would have to be made just for this. In a closed cave,
        // the best case there is, that made the frame 10% slower.
        if !self.active && self.late_tries {
            return false;
        }
        let (water, clouds) = (self.water, self.clouds);
        let fits = |l: &&Late| {
            (match l.what {
                What::Water(..) => water,
                What::Clouds(_) => clouds,
            }) && l.draws.iter().all(|d| d[0] >= 0 && d[1] > 0 && d[1] % 6 == 0 && d[2] >= 0 && d[2] % 4 == 0)
        };
        let picked: Vec<&Late> = lates.iter().filter(fits).collect();
        let faces: u64 = picked.iter().flat_map(|l| l.draws.iter()).map(|d| d[1] as u64 / 6).sum();
        if faces < if self.late_tries { LATE_PAYS } else { 1 } {
            return false;
        }
        let shared = MTLResourceOptions::StorageModeShared;
        let (mut groups, mut jobs, mut args, mut asked) = (vec![], vec![], vec![], 0);
        for l in &picked {
            self.late_words.push((l.word, Drawn { from: args.len(), count: l.draws.len(), index: l.index }));
            match l.what {
                What::Water(v, region) => {
                    let geometry = self.geometry.entry(v).or_insert_with(|| Geometry::new(dev, unsafe { &*(v as *const Buf) }, Layout::PLAIN, vec![0]));
                    if !self.late_boxes.contains(&v) {
                        self.late_boxes.push(v);
                    }
                    self.late_used.push(l.index.0);
                    let last = geometry.vertices as u32 / 4;
                    for &[first, count, base] in l.draws.iter() {
                        let (from, faces) = (base as u32 / 4, count as u32 / 6);
                        // Every cluster the draw touches gets a job, and every 32 faces of its index list too.
                        let (a, b) = (from / 32, (from + faces).min(last).div_ceil(32));
                        geometry.need(a, b);
                        for k in 0..faces.div_ceil(32).max(b.saturating_sub(a)) {
                            jobs.push(LateJob {
                                group: groups.len() as u32,
                                draw: args.len() as u32,
                                first: first as u32 + k * 192,
                                base: base as u32,
                                n: faces.saturating_sub(k * 32).min(32),
                                faces,
                                cluster: (a + k).min(b.saturating_sub(1)),
                            });
                        }
                        args.push([0, 1, first as u32, base as u32, 0]);
                        asked += faces as u64;
                    }
                    groups.push(LateGroup { at: region, kind: l.index.1 as u32, boxes: geometry.boxes.gpuAddress(), index: unsafe { &*(l.index.0 as *const Buf) }.gpuAddress() });
                }
                What::Clouds(c) => {
                    for &[first, count, base] in l.draws.iter() {
                        self.skies.push((c, args.len() as u32, count as u32));
                        args.push([0, 1, first as u32, base as u32, 0]);
                        asked += count as u64 / 6;
                    }
                }
            }
        }
        self.late_used.sort_unstable();
        self.late_used.dedup();
        self.late_globals = globals;
        self.late_params = Params { screen: [screen.0 as f32, screen.1 as f32], jobs: jobs.len() as u32, groups: groups.len() as u32, block: 0, slack: SLACK };
        unsafe {
            let j = room(dev, &mut slot.jobs, jobs.len().max(1) * size_of::<LateJob>(), shared);
            std::ptr::copy_nonoverlapping(jobs.as_ptr(), j.contents().as_ptr() as *mut LateJob, jobs.len());
            let g = room(dev, &mut slot.groups, groups.len().max(1) * size_of::<LateGroup>(), shared);
            std::ptr::copy_nonoverlapping(groups.as_ptr(), g.contents().as_ptr() as *mut LateGroup, groups.len());
            let a = room(dev, &mut slot.args, args.len() * 20, shared);
            std::ptr::copy_nonoverlapping(args.as_ptr(), a.contents().as_ptr() as *mut [u32; 5], args.len());
        }
        slot.asked = (args.len(), asked);
        true
    }

    /// Sends a few chunks through each pack shader: many at first, then one every few frames, in case the wind picks up.
    pub fn probe(&mut self, cb: &ProtocolObject<dyn MTLCommandBuffer>, batches: &[Batch], cameras: &[Camera], screen: (u64, u64)) {
        let enough = Self::enough(batches.len());
        let probes = || cameras.iter().filter_map(|c| c.1?.probe.as_ref());
        if !self.solid || probes().next().is_none() || probes().any(|p| matches!(p.verdict(enough), Verdict::Strange(..))) {
            return;
        }
        let new = probes().any(|p| p.sent.get() < enough);
        if !new && self.frame % 4 != 0 {
            return;
        }
        let Some(e) = Probe::open(cb, screen) else { return };
        for _ in 0..if new { 6 } else { 1 } {
            self.probed = (self.probed + 1) % batches.len();
            let b = &batches[self.probed];
            let (at, lens) = &cameras[b.camera as usize];
            if let Some(p) = lens.and_then(|l| l.probe.as_ref()) {
                unsafe { p.draw(&e, b, *at) };
            }
        }
        e.endEncoding();
    }

    fn enough(batches: usize) -> u32 {
        (batches as u32).clamp(1, 24)
    }

    /// Whether the blocks are where their boxes say, and how much room the ones that sway need.
    fn trust(&mut self, cameras: &[Camera], batches: usize) -> bool {
        let mut far = 0f32;
        for l in cameras.iter().filter_map(|c| c.1) {
            match l.probe.as_ref().map(|p| p.verdict(Self::enough(batches))) {
                Some(Verdict::Sways(d)) => far = far.max(d),
                Some(Verdict::Strange(still, sway)) => {
                    if !self.strange {
                        eprintln!("[Rusty] this pack moves blocks by {still} and {sway}, so its hidden blocks are drawn");
                    }
                    self.strange = true;
                    return false;
                }
                _ => return false,
            }
        }
        self.strange = false;
        // Half as much again, in steps of a quarter block so the boxes are rarely redone.
        let room = (far * 1.5 / 0.25).ceil() * 0.25;
        if room != self.sway && cameras.iter().any(|c| c.1.is_some()) {
            eprintln!("[Rusty] blocks sway by {far} at most, giving them {room}");
            self.sway = room;
            for g in self.geometry.values_mut().filter(|g| g.layout.id != 0) {
                g.stale.fill(u64::MAX);
            }
        }
        true
    }

    fn plan_solid(&mut self, dev: &Dev, batches: &[Batch], screen: (u64, u64)) -> bool {
        let frame = self.frame;
        let began = std::time::Instant::now();
        let faces: u64 = batches.iter().flat_map(|b| b.draws).map(|d| d[1] as u64 / 6).sum();

        // This slot's last frame is long finished, so its result can be read.
        let slot = &mut self.slots[frame as usize % SLOTS];
        if let (Some(args), (n, asked)) = (&slot.args, std::mem::take(&mut slot.asked))
            && n > 0
        {
            let a = unsafe { std::slice::from_raw_parts(args.contents().as_ptr() as *const [u32; 5], n) };
            self.score = (a.iter().map(|a| a[0] as u64 / 6).sum(), asked);
            if let Some(l) = &slot.alive {
                self.clusters_seen = (unsafe { *(l.contents().as_ptr() as *const u32).add(3) }, slot.asked_jobs);
            }
            // Wide open views where nearly everything shows take a break from testing.
            if self.awake > 8 && self.score.0 * 10 > asked * 9 {
                (self.rest, self.awake) = (120, 0);
            }
        }
        if !self.solid {
            return false;
        }
        if self.rest > 0 {
            self.rest -= 1;
            return false;
        }
        if faces * 2 < WORTH_IT || batches.iter().any(|b| b.draws.iter().any(|d| d[0] != 0 || d[2] < 0)) {
            return false;
        }
        self.awake += 1;

        let most: usize = batches.iter().flat_map(|b| b.draws).map(|d| d[1] as usize / 192 + 2).sum();
        let jobs = room(dev, &mut slot.jobs, most * size_of::<Job>(), MTLResourceOptions::StorageModeShared);
        let mut out = jobs.contents().as_ptr() as *mut Job;
        let mut n = 0usize;
        for (group, b) in batches.iter().enumerate() {
            let vertices = unsafe { &*(b.buffer as *const Buf) };
            // A shader pack was switched on or off, so what was known no longer fits.
            let mut starts: Vec<u32> = (0..4).filter(|s| *s == 0 || b.draws.iter().any(|d| d[2] as u32 % 4 == *s)).collect();
            if let Some(g) = self.geometry.get(&b.buffer)
                && (g.layout != b.layout || starts.iter().any(|s| !g.starts.contains(s)))
            {
                if g.layout == b.layout {
                    starts.extend(g.starts.iter().filter(|s| !starts.contains(s)).copied().collect::<Vec<_>>());
                }
                self.trash.push((frame, self.geometry.remove(&b.buffer).unwrap()));
            }
            let g = self.geometry.entry(b.buffer).or_insert_with(|| Geometry::new(dev, vertices, b.layout, starts));
            self.groups.push(Group {
                at: b.region,
                camera: b.camera,
                clusters: g.clusters as u32,
                starts: g.packed_starts(),
                boxes: g.boxes.gpuAddress(),
                small: g.small.gpuAddress(),
                seen: g.seen.gpuAddress(),
            });
            if !self.used.contains(&b.buffer) {
                self.used.push(b.buffer);
            }
            for &[_, count, base] in b.draws {
                // Faces, counted from the start of the buffer.
                let (from, to) = (base as u32 / 4, base as u32 / 4 + count as u32 / 6);
                let set = g.starts.iter().position(|s| *s == base as u32 % 4).unwrap() as u32 * g.clusters as u32;
                g.need(set + from / 32, set + to.div_ceil(32));
                for cluster in from / 32..to.div_ceil(32) {
                    let (a, b) = (from.max(cluster * 32) - cluster * 32, to.min(cluster * 32 + 32) - cluster * 32);
                    if b > a {
                        unsafe {
                            out.write(Job { group: group as u32, cluster: set + cluster, mask: (u32::MAX >> (32 - (b - a))) << a });
                            out = out.add(1);
                        }
                        n += 1;
                    }
                }
            }
        }
        // The running totals are done in one go of 1024 threads, so there can be at most 1024 blocks.
        let block = (n as u32).div_ceil(1024).next_power_of_two().max(32);
        self.params = Params { screen: [screen.0 as f32, screen.1 as f32], jobs: n as u32, groups: self.groups.len() as u32, block, slack: SLACK };

        let (shared, private) = (MTLResourceOptions::StorageModeShared, MTLResourceOptions::StorageModePrivate);
        unsafe {
            let g = room(dev, &mut slot.groups, self.groups.len() * size_of::<Group>(), shared);
            std::ptr::copy_nonoverlapping(self.groups.as_ptr(), g.contents().as_ptr() as *mut Group, self.groups.len());
            let s = room(dev, &mut slot.sums, 1025 * 4, shared);
            *(s.contents().as_ptr() as *mut u32) = 0;
            let a = room(dev, &mut slot.args, self.groups.len() * 2 * 20, shared);
            let l = room(dev, &mut slot.alive, (n + 4) * 4, shared);
            *(l.contents().as_ptr() as *mut [u32; 4]) = [0, 1, 1, 0];
            // Regions with nothing to show must come out as zero, not as last time's numbers.
            std::ptr::write_bytes(a.contents().as_ptr() as *mut u8, 0, self.groups.len() * 2 * 20);
        }
        room(dev, &mut slot.masks, n * 4, private);
        room(dev, &mut slot.list, faces as usize * 24, private);
        slot.asked = (self.groups.len() * 2, faces);
        slot.asked_jobs = n as u32;
        self.plan_ns = began.elapsed().as_nanos() as u64;
        true
    }

    fn textures(&mut self, dev: &Dev, w: u64, h: u64) {
        if self.size == (w, h) {
            return;
        }
        self.size = (w, h);
        let (mut w, mut h) = (w, h);
        self.levels = (0..3)
            .map(|_| {
                (w, h) = (w.div_ceil(4), h.div_ceil(4));
                let d = MTLTextureDescriptor::new();
                unsafe {
                    d.setWidth(w as usize);
                    d.setHeight(h as usize);
                }
                d.setPixelFormat(MTLPixelFormat::R32Float);
                d.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite);
                d.setStorageMode(MTLStorageMode::Private);
                dev.newTextureWithDescriptor(&d).expect("depth pyramid")
            })
            .collect();
    }

    /// Works out one phase's draw list. `depth` is None for the first phase.
    pub fn run(&mut self, dev: &Dev, cb: &ProtocolObject<dyn MTLCommandBuffer>, depth: Option<&ProtocolObject<dyn MTLTexture>>, profile: &mut Option<crate::profile::Recorder>, draws: u32) {
        let detail = profile.as_ref().is_some_and(|p| p.detail);
        let mut open = |name: &str| {
            let d = MTLComputePassDescriptor::new();
            if let Some(p) = profile {
                p.compute(&d, name, draws);
            }
            cb.computeCommandEncoderWithDescriptor(&d).expect("compute encoder")
        };
        let mut e = open(if depth.is_none() { "cull: known" } else { "cull: test" });
        let get = |b: &Option<Obj<dyn MTLBuffer>>| b.clone().unwrap();
        unsafe {
            // Boxes that are out of date and needed now.
            let all: usize = self.used.iter().chain(&self.late_boxes).map(|b| self.geometry[b].todo.len()).sum();
            if all > 0 {
                let todo = room(dev, &mut self.slots[self.frame as usize % SLOTS].todo, all * 4, MTLResourceOptions::StorageModeShared);
                let mut at = 0;
                for b in self.used.iter().chain(&self.late_boxes) {
                    let g = self.geometry.get_mut(b).unwrap();
                    let n = g.todo.len();
                    if n == 0 {
                        continue;
                    }
                    std::ptr::copy_nonoverlapping(g.todo.as_ptr(), (todo.contents().as_ptr() as *mut u32).add(at), n);
                    g.todo.clear();
                    let range = [g.vertices as u32, g.layout.words, g.layout.id, g.clusters as u32, g.packed_starts(), self.sway.to_bits()];
                    e.setComputePipelineState(&self.build);
                    e.setBuffer_offset_atIndex(Some(&*(*b as *const Buf)), 0, 0);
                    e.setBuffer_offset_atIndex(Some(&g.boxes), 0, 1);
                    e.setBytes_length_atIndex(NonNull::from(&range).cast(), size_of_val(&range), 2);
                    e.setBuffer_offset_atIndex(Some(&g.small), 0, 3);
                    e.setBuffer_offset_atIndex(Some(&todo), at * 4, 4);
                    e.dispatchThreads_threadsPerThreadgroup(line(n), line(32));
                    at += n;
                }
            }
            if let Some(depth) = depth {
                self.textures(dev, depth.width() as u64, depth.height() as u64);
                for (i, dst) in self.levels.iter().enumerate() {
                    e.setComputePipelineState(if i == 0 { &self.first } else { &self.next });
                    e.setTexture_atIndex(Some(if i == 0 { depth } else { &self.levels[i - 1] }), 0);
                    e.setTexture_atIndex(Some(dst), 1);
                    e.dispatchThreads_threadsPerThreadgroup(size2(dst.width() as u64, dst.height() as u64), size2(8, 8));
                }
            }
            if self.active {
            let slot = &mut self.slots[self.frame as usize % SLOTS];
            let made = room(dev, &mut slot.lens, self.cameras.len() * 128, MTLResourceOptions::StorageModePrivate);
            let mut globals = (&*made, 0);
            for (i, ((b, at), lens)) in self.cameras.iter().enumerate() {
                let from = &*(*b as *const Buf);
                match lens {
                    None => globals = (from, *at as usize),
                    Some(lens) if depth.is_none() => {
                        e.setComputePipelineState(lens);
                        e.setBuffer_offset_atIndex(Some(from), *at as usize, 0);
                        e.setBuffer_offset_atIndex(Some(&made), i * 128, 1);
                        e.dispatchThreads_threadsPerThreadgroup(line(1), line(1));
                    }
                    _ => {}
                }
            }
            let (jobs, groups, masks, sums, args, list) = (get(&slot.jobs), get(&slot.groups), get(&slot.masks), get(&slot.sums), get(&slot.args), get(&slot.list));
            let alive = get(&slot.alive);
            let list_of = |f: &dyn Fn(u64, &Geometry) -> u64| -> Vec<NonNull<ProtocolObject<dyn MTLResource>>> {
                // Every buffer is also a resource, and the pointer is the same object.
                self.used.iter().map(|b| NonNull::from(ProtocolObject::<dyn MTLResource>::from_ref(&*(f(*b, &self.geometry[b]) as *const Buf)))).collect()
            };
            let ptr = |b: &Obj<dyn MTLBuffer>| objc2::rc::Retained::as_ptr(b) as *const () as u64;
            let mut read = list_of(&|_, g| ptr(&g.boxes));
            read.extend(list_of(&|_, g| ptr(&g.small)));
            let mut both = list_of(&|_, g| ptr(&g.seen));
            let half = if depth.is_some() { self.params.groups as usize * 20 } else { 0 };
            let mut bind = |e: &ProtocolObject<dyn MTLComputeCommandEncoder>| {
            e.useResources_count_usage(NonNull::new_unchecked(read.as_mut_ptr()), read.len(), MTLResourceUsage::Read);
            e.useResources_count_usage(NonNull::new_unchecked(both.as_mut_ptr()), both.len(), MTLResourceUsage::Read | MTLResourceUsage::Write);
            e.setBuffer_offset_atIndex(Some(&jobs), 0, 0);
            e.setBuffer_offset_atIndex(Some(&groups), 0, 1);
            e.setBuffer_offset_atIndex(Some(globals.0), globals.1, 2);
            e.setBytes_length_atIndex(NonNull::from(&self.params).cast(), size_of::<Params>(), 3);
            e.setBuffer_offset_atIndex(Some(&masks), 0, 4);
            e.setBuffer_offset_atIndex(Some(&sums), 0, 5);
            e.setBuffer_offset_atIndex(Some(&list), 0, 6);
            e.setBuffer_offset_atIndex(Some(&args), half, 7);
            e.setBuffer_offset_atIndex(Some(&alive), 0, 8);
            if let Some(depth) = depth {
                e.setTexture_atIndex(Some(depth), 0);
                for (i, t) in self.levels.iter().enumerate() {
                    e.setTexture_atIndex(Some(t), 1 + i);
                }
            }
            };
            bind(&e);
            // RUSTY_PROFILE=detail times each step in an encoder of its own.
            let mut split = |e: &mut Obj<dyn MTLComputeCommandEncoder>, name: &str| {
                if detail {
                    e.endEncoding();
                    *e = open(name);
                    bind(e);
                }
            };
            let n = self.params.jobs as usize;
            if depth.is_some() {
                split(&mut e, "cull: clusters");
                e.setComputePipelineState(&self.clusters);
                e.dispatchThreads_threadsPerThreadgroup(line(n), line(32));
                split(&mut e, "cull: faces");
                e.setComputePipelineState(&self.faces);
                e.dispatchThreadgroupsWithIndirectBuffer_indirectBufferOffset_threadsPerThreadgroup(&alive, 0, line(512));
            } else {
                e.setComputePipelineState(&self.known);
                e.dispatchThreads_threadsPerThreadgroup(line(n), line(32));
            }
            split(&mut e, "cull: list");
            e.setThreadgroupMemoryLength_atIndex(32 * 4, 0);
            for (p, (n, group)) in self.list.iter().zip([(n.div_ceil(self.params.block as usize), 32), (1024, 1024), (n, 32), (self.params.groups as usize, 32)]) {
                e.setComputePipelineState(p);
                e.dispatchThreads_threadsPerThreadgroup(line(n), line(group));
            }
            }
            if let Some(depth) = depth.filter(|_| !self.late_words.is_empty()) {
                if detail {
                    e.endEncoding();
                    e = open("cull: water, clouds");
                }
                self.run_late(&e, depth);
            }
        }
        e.endEncoding();
    }

    unsafe fn run_late(&self, e: &ProtocolObject<dyn MTLComputeCommandEncoder>, depth: &ProtocolObject<dyn MTLTexture>) {
        let slot = &self.late_slots[self.frame as usize % SLOTS];
        let buf = |b: u64| unsafe { &*(b as *const Buf) };
        unsafe {
            e.setBuffer_offset_atIndex(slot.args.as_deref(), 0, 7);
            if self.late_params.jobs > 0 {
                let boxes = self.late_boxes.iter().map(|b| objc2::rc::Retained::as_ptr(&self.geometry[b].boxes) as *const () as u64);
                let mut read: Vec<NonNull<ProtocolObject<dyn MTLResource>>> =
                    self.late_used.iter().copied().chain(boxes).map(|b| NonNull::from(ProtocolObject::<dyn MTLResource>::from_ref(buf(b)))).collect();
                e.useResources_count_usage(NonNull::new_unchecked(read.as_mut_ptr()), read.len(), MTLResourceUsage::Read);
                e.setBuffer_offset_atIndex(slot.jobs.as_deref(), 0, 0);
                e.setBuffer_offset_atIndex(slot.groups.as_deref(), 0, 1);
                e.setBuffer_offset_atIndex(Some(buf(self.late_globals.0)), self.late_globals.1 as usize, 2);
                e.setBytes_length_atIndex(NonNull::from(&self.late_params).cast(), size_of::<Params>(), 3);
                e.setTexture_atIndex(Some(depth), 0);
                for (i, t) in self.levels.iter().enumerate() {
                    e.setTexture_atIndex(Some(t), 1 + i);
                }
                e.setComputePipelineState(&self.late[0]);
                e.dispatchThreadgroups_threadsPerThreadgroup(line((self.late_params.jobs as usize).div_ceil(16)), line(512));
            }
            let blocks = &self.levels[2];
            for &([info, lens], draw, count) in &self.skies {
                e.setBuffer_offset_atIndex(Some(buf(info.0)), info.1 as usize, 0);
                e.setBuffer_offset_atIndex(Some(buf(lens.0)), lens.1 as usize, 1);
                let sky = Sky { draw, count, screen: self.late_params.screen };
                e.setBytes_length_atIndex(NonNull::from(&sky).cast(), size_of::<Sky>(), 3);
                e.setTexture_atIndex(Some(blocks), 0);
                e.setComputePipelineState(&self.late[1]);
                e.dispatchThreads_threadsPerThreadgroup(size2(blocks.width() as u64, blocks.height() as u64), size2(8, 4));
            }
        }
    }

    /// The same for one water or cloud draw, found by its place in the frame's words.
    pub fn late_draw(&self, word: usize) -> Option<(Obj<dyn MTLBuffer>, Drawn)> {
        let (_, d) = self.late_words.iter().find(|w| w.0 == word)?;
        Some((self.late_slots[self.frame as usize % SLOTS].args.clone()?, *d))
    }

    /// Where the draw for a group sits: argument buffer, offset, and the index list.
    pub fn draw(&self, group: usize, second: bool) -> (Obj<dyn MTLBuffer>, usize, Obj<dyn MTLBuffer>) {
        let slot = &self.slots[self.frame as usize % SLOTS];
        let at = group + if second { self.params.groups as usize } else { 0 };
        (slot.args.clone().unwrap(), at * 20, slot.list.clone().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::words;

    #[test]
    fn words_cover_exactly_the_range() {
        for (from, to) in [(0, 0), (5, 5), (64, 64), (0, 1), (63, 65), (3, 200), (64, 128), (127, 128), (10, 9)] {
            let mut got = vec![];
            for (w, bits) in words(from, to) {
                got.extend((0..64).filter(|b| bits >> b & 1 == 1).map(|b| w as u64 * 64 + b));
            }
            assert_eq!(got, (from..to).collect::<Vec<_>>(), "{from}..{to}");
        }
    }
}
