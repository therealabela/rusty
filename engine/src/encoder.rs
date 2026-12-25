//! Turns one frame's command words into Metal calls.
use crate::capture::size;
use crate::cull::{Batch, Camera, Culler, Late, What};
use crate::formats::*;
use crate::pipeline::*;
use crate::surface::Surface;
use crate::{Dev, Obj, QueryPool};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSRange;
use objc2_metal::*;
use objc2_quartz_core::CAMetalDrawable;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;

type Tex = ProtocolObject<dyn MTLTexture>;
type Buf = ProtocolObject<dyn MTLBuffer>;
type Smp = ProtocolObject<dyn MTLSamplerState>;

pub mod op {
    pub const BEGIN_PASS: u64 = 1;
    pub const END_PASS: u64 = 2;
    pub const PIPELINE: u64 = 3;
    pub const BUFFER: u64 = 4;
    pub const TEXTURE: u64 = 5;
    pub const TEXEL: u64 = 6;
    pub const SCISSOR: u64 = 7;
    pub const VERTEX: u64 = 8;
    pub const INDEX: u64 = 9;
    pub const DRAW_INDEXED: u64 = 10;
    pub const DRAW: u64 = 11;
    pub const MULTI_INDEXED: u64 = 12;
    pub const MULTI: u64 = 13;
    pub const INDEXED_INDIRECT: u64 = 14;
    pub const INDIRECT: u64 = 15;
    pub const PUSH: u64 = 16;
    /// Width and height, until the pass ends.
    pub const VIEWPORT: u64 = 17;
    pub const COPY_BB: u64 = 20;
    pub const COPY_BT: u64 = 21;
    pub const COPY_TB: u64 = 22;
    pub const COPY_TT: u64 = 23;
    pub const CLEAR_COLOR: u64 = 24;
    pub const CLEAR_DEPTH: u64 = 25;
    pub const CLEAR_REGION: u64 = 26;
    /// Like COPY_BB, for a target nothing in this frame has used yet, so it can go before everything.
    pub const COPY_EARLY: u64 = 27;
    /// Java wrote to this buffer itself: buffer, offset, length.
    pub const WROTE: u64 = 28;
    /// Fills the smaller sizes of a texture from its biggest one.
    pub const MIPMAPS: u64 = 29;
    pub const RELEASE: u64 = 30;
    pub const FREE_PIPELINE: u64 = 31;
    pub const PRESENT: u64 = 32;
    pub const TIMESTAMP: u64 = 33;
}

#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub passes: u32,
    pub merged: u32,
    pub folded_clears: u32,
    pub blits: u32,
    pub draws: u32,
    /// 1 when the frame went to the screen.
    pub shown: u32,
}

#[derive(Clone, Copy, PartialEq, Default)]
struct Target {
    tex: u64,
    level: u64,
}

#[derive(Clone, PartialEq, Default)]
struct PassKey {
    color: [Target; 8],
    n: usize,
    depth: Target,
}

/// What is currently set on the render encoder, so repeats can be skipped.
struct Bound {
    pipeline: u64,
    vbuf: [(u64, u64); 31],
    fbuf: [(u64, u64); 31],
    vtex: [(u64, u64); 31],
    ftex: [(u64, u64); 31],
    scissor: [u64; 4],
}
impl Bound {
    const NONE: Bound = Bound {
        pipeline: 0,
        vbuf: [(0, 0); 31],
        fbuf: [(0, 0); 31],
        vtex: [(0, 0); 31],
        ftex: [(0, 0); 31],
        scissor: [u64::MAX; 4],
    };
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// No culling: draws go out as they come.
    Plain,
    /// Terrain that was visible lately goes out, the rest is noted down.
    First,
    /// Only terrain that was skipped and then proven visible goes out.
    Second,
}

enum Enc {
    None,
    Render(Obj<dyn MTLRenderCommandEncoder>),
    Blit(Obj<dyn MTLBlitCommandEncoder>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Clear {
    Color([f32; 4]),
    Depth(f64),
}

pub struct Frame<'a> {
    dev: &'a Dev,
    builtins: &'a mut Builtins,
    cb: Obj<dyn MTLCommandBuffer>,
    enc: Enc,
    in_pass: bool,
    key: PassKey,
    size: (u64, u64),
    /// What the viewport is set to.
    view: (u64, u64),
    depth_format: MTLPixelFormat,
    bound: Bound,
    index: (u64, MTLIndexType),
    topology: Topology,
    /// Clears that have not been needed yet. They can wait here across frames.
    pub pending: Vec<(u64, Clear)>,
    /// Textures that still hold nothing but this clear, so clearing them again is pointless.
    pub clean: Vec<(u64, Clear)>,
    early: Option<Obj<dyn MTLBlitCommandEncoder>>,
    before: Obj<dyn MTLCommandBuffer>,
    cull: Option<&'a mut Culler>,
    /// None when the frame has to be drawn with the shaders exactly as they came.
    pub fog: Option<&'a mut crate::fog::Fog>,
    shape: Option<u32>,
    phase: Phase,
    /// Which batch of terrain comes next, in the order `terrain_plan` found them.
    group: usize,
    terrain: bool,
    /// Water and clouds of this frame have been tested.
    late: bool,
    texel: HashMap<(u64, u64, u64, u64), Obj<dyn MTLTexture>>,
    pub stamps: Vec<(u64, u64, bool)>,
    pub stats: Stats,
    pub errors: Vec<String>,
    pub profile: Option<crate::profile::Recorder>,
    /// For checking: which of a frame's two runs this is.
    pub take: Take,
    pub copy_shown: Option<Obj<dyn MTLBuffer>>,
    /// Where big buffers go when the game lets go of them, and which frame this is.
    pub(crate) keep: Option<(&'a std::sync::Arc<crate::Done>, u64)>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Take {
    Only,
    /// Draws, but lets go of nothing and shows nothing.
    First,
    /// Everything is already uploaded, so no copies.
    Second,
}

unsafe fn tex<'a>(p: u64) -> &'a Tex {
    unsafe { &*(p as *const Tex) }
}
unsafe fn buf<'a>(p: u64) -> &'a Buf {
    unsafe { &*(p as *const Buf) }
}
fn rgba(a: u64, b: u64) -> [f32; 4] {
    [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32].map(f32::from_bits)
}
fn mtl_clear(c: [f32; 4]) -> MTLClearColor {
    MTLClearColor { red: c[0] as f64, green: c[1] as f64, blue: c[2] as f64, alpha: c[3] as f64 }
}
fn origin(x: u64, y: u64) -> MTLOrigin {
    MTLOrigin { x: x as usize, y: y as usize, z: 0 }
}
pub fn size2(w: u64, h: u64) -> MTLSize {
    MTLSize { width: w as usize, height: h as usize, depth: 1 }
}

impl<'a> Frame<'a> {
    pub fn new(
        dev: &'a Dev, builtins: &'a mut Builtins, cull: Option<&'a mut Culler>, before: Obj<dyn MTLCommandBuffer>, cb: Obj<dyn MTLCommandBuffer>,
        pending: Vec<(u64, Clear)>, clean: Vec<(u64, Clear)>,
    ) -> Self {
        Frame {
            dev,
            builtins,
            cb,
            enc: Enc::None,
            in_pass: false,
            key: PassKey::default(),
            size: (0, 0),
            view: (0, 0),
            depth_format: MTLPixelFormat::Invalid,
            bound: Bound::NONE,
            index: (0, MTLIndexType::UInt16),
            topology: Topology::Plain(MTLPrimitiveType::Triangle),
            pending,
            clean,
            early: None,
            before,
            cull,
            fog: None,
            shape: None,
            phase: Phase::Plain,
            group: 0,
            terrain: false,
            late: false,
            texel: HashMap::new(),
            stamps: vec![],
            stats: Stats::default(),
            errors: vec![],
            profile: crate::profile::Recorder::new(dev),
            take: Take::Only,
            copy_shown: None,
            keep: None,
        }
    }

    /// # Safety
    /// Every pointer in the words must be a live object handed out by this library.
    pub unsafe fn run(&mut self, w: &[u64]) {
        let plan = unsafe { Plan::find(w) };
        self.shape = self.fog.as_mut().and_then(|f| unsafe { f.shape(w) });
        // Everything before `ready` may still be uploading chunks.
        unsafe { self.play(&w[..plan.ready]) };
        if plan.cameras.iter().any(|c| c.1.is_some()) {
            self.end_encoder();
        }
        let (mut solid, mut late) = (false, false);
        if let Some(c) = self.cull.as_mut()
            && !plan.batches.is_empty()
            && plan.depth != 0
        {
            let t = unsafe { tex(plan.depth) };
            let size = (t.width() as u64, t.height() as u64);
            c.probe(&self.cb, &plan.batches, &plan.cameras, size);
            solid = c.plan(self.dev, &plan.batches, &plan.cameras, size);
            late = c.plan_late(self.dev, &plan.lates, plan.globals, size);
        }
        if solid || late {
            let (start, end) = (plan.passes[0].0, plan.passes[plan.passes.len() - 1].1);
            self.end_encoder();
            if solid {
                self.cull.as_mut().unwrap().run(self.dev, &self.cb, None, &mut self.profile, self.stats.draws);
            }
            unsafe {
                self.play(&w[plan.ready..start]);
                self.phase = if solid { Phase::First } else { Phase::Plain };
                self.play(&w[start..end]);
                self.end_encoder();
                self.cull.as_mut().unwrap().run(self.dev, &self.cb, Some(tex(plan.depth)), &mut self.profile, self.stats.draws);
                if solid {
                    self.phase = Phase::Second;
                    self.group = 0;
                    for &(from, to) in &plan.passes {
                        self.play(&w[from..to]);
                    }
                    self.phase = Phase::Plain;
                }
                self.late = late;
                self.play(&w[end..]);
                self.late = false;
            }
        } else {
            unsafe { self.play(&w[plan.ready..]) };
        }
        self.end_encoder();
        if let Some(e) = self.early.take() {
            e.endEncoding();
        }
    }

    unsafe fn play(&mut self, w: &[u64]) {
        let mut i = 0;
        while i < w.len() {
            i += 1 + unsafe { self.step(w[i], &w[i + 1..]) };
        }
    }

    unsafe fn step(&mut self, code: u64, a: &[u64]) -> usize {
        match (self.take, code) {
            (Take::First, op::RELEASE | op::FREE_PIPELINE | op::TIMESTAMP) => return size_after(code),
            (Take::First | Take::Second, op::PRESENT) => {
                self.flush_clears(&[a[1]]);
                self.end_encoder();
                crate::verify::copy(&self.cb, unsafe { tex(a[1]) }, self.copy_shown.as_ref().unwrap());
                if self.take == Take::First {
                    return 4;
                }
            }
            (Take::Second, op::COPY_BB | op::COPY_EARLY | op::WROTE) => return size_after(code),
            _ => {}
        }
        unsafe {
            match code {
                op::BEGIN_PASS => self.begin_pass(a),
                op::END_PASS => {
                    // The encoder stays open: if the next pass has the same targets it just carries on.
                    self.in_pass = false;
                    0
                }
                op::PIPELINE => {
                    self.set_pipeline(a[0]);
                    1
                }
                op::BUFFER => {
                    self.bind_buffer(a[0], a[1], a[2]);
                    3
                }
                op::TEXTURE => {
                    self.bind_texture(a[0], a[1], a[2]);
                    3
                }
                op::TEXEL => {
                    self.bind_texel(a[0], a[1], a[2], a[3], a[4]);
                    5
                }
                op::SCISSOR => {
                    self.scissor([a[0], a[1], a[2], a[3]]);
                    4
                }
                op::VIEWPORT => {
                    self.viewport(a[0], a[1]);
                    2
                }
                op::MIPMAPS => {
                    self.dirty(&[a[0]]);
                    self.blit(&[a[0]]).generateMipmapsForTexture(tex(a[0]));
                    1
                }
                op::VERTEX => {
                    self.bind_buffer((VERTEX_SLOT_TOP as u64 - a[0]) | 1 << 8, a[1], a[2]);
                    3
                }
                op::INDEX => {
                    self.index = (a[0], if a[1] == 1 { MTLIndexType::UInt32 } else { MTLIndexType::UInt16 });
                    2
                }
                op::DRAW_INDEXED => {
                    if self.late_draw(a) {
                        return 5;
                    }
                    self.draw_indexed(a[0], a[1], a[2], a[3] as i64, a[4]);
                    5
                }
                op::DRAW => {
                    self.draw(a[0], a[1], a[2], a[3]);
                    4
                }
                op::MULTI_INDEXED => {
                    let n = a[2] as usize;
                    let d = std::slice::from_raw_parts(a[3..].as_ptr() as *const [i32; 3], n);
                    if self.late_draw(a) {
                        return 3 + (n * 12).div_ceil(8);
                    }
                    if self.phase != Phase::Plain && self.terrain {
                        self.terrain_draw();
                        return 3 + (n * 12).div_ceil(8);
                    }
                    for &[first, count, base] in d {
                        self.draw_indexed(count as u64, a[0], first as u32 as u64, base as i64, a[1]);
                    }
                    3 + (n * 12).div_ceil(8)
                }
                op::MULTI => {
                    let n = a[2] as usize;
                    for &d in &a[3..3 + n] {
                        self.draw(d >> 32, a[0], d & 0xffff_ffff, a[1]);
                    }
                    3 + n
                }
                op::INDEXED_INDIRECT => {
                    if let (Enc::Render(e), Topology::Plain(t)) = (&self.enc, self.topology) {
                        for k in 0..a[2] {
                            e.drawIndexedPrimitives_indexType_indexBuffer_indexBufferOffset_indirectBuffer_indirectBufferOffset(
                                t, self.index.1, buf(self.index.0), 0, buf(a[0]), (a[1] + k * 20) as usize,
                            );
                        }
                        self.stats.draws += a[2] as u32;
                    }
                    3
                }
                op::INDIRECT => {
                    if let (Enc::Render(e), Topology::Plain(t)) = (&self.enc, self.topology) {
                        for k in 0..a[2] {
                            e.drawPrimitives_indirectBuffer_indirectBufferOffset(t, buf(a[0]), (a[1] + k * 16) as usize);
                        }
                        self.stats.draws += a[2] as u32;
                    }
                    3
                }
                op::PUSH => {
                    let n = a[0] as usize;
                    if let Enc::Render(e) = &self.enc {
                        let p = NonNull::new_unchecked(a[1..].as_ptr() as *mut c_void);
                        e.setVertexBytes_length_atIndex(p, n, PUSH_SLOT);
                        e.setFragmentBytes_length_atIndex(p, n, PUSH_SLOT);
                    }
                    1 + n.div_ceil(8)
                }
                op::WROTE => {
                    self.wrote(a[0], a[1], a[2]);
                    3
                }
                op::COPY_BB => {
                    if crate::watch() && a[4] > 4 << 20 {
                        eprintln!("[watch] copy of {} MB", a[4] >> 20);
                    }
                    self.wrote(a[2], a[3], a[4]);
                    if a[4] > 0 {
                        self.blit(&[]).copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                            buf(a[0]), a[1] as usize, buf(a[2]), a[3] as usize, a[4] as usize,
                        );
                    }
                    5
                }
                op::COPY_EARLY => {
                    if crate::watch() && a[4] > 4 << 20 {
                        eprintln!("[watch] early copy of {} MB", a[4] >> 20);
                    }
                    self.wrote(a[2], a[3], a[4]);
                    let e = self.early.get_or_insert_with(|| self.before.blitCommandEncoder().expect("blit encoder"));
                    e.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(buf(a[0]), a[1] as usize, buf(a[2]), a[3] as usize, a[4] as usize);
                    5
                }
                op::COPY_BT => {
                    // buffer, offset, bytes per row, texture, level, layer, x, y, w, h
                    if a[8] > 0 && a[9] > 0 {
                        self.dirty(&[a[3]]);
                        self.blit(&[a[3]]).copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                            buf(a[0]), a[1] as usize, a[2] as usize, (a[2] * a[9]) as usize, size2(a[8], a[9]),
                            tex(a[3]), a[5] as usize, a[4] as usize, origin(a[6], a[7]),
                        );
                    }
                    10
                }
                op::COPY_TB => {
                    // texture, level, x, y, w, h, buffer, offset, bytes per row
                    self.blit(&[a[0]]).copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                        tex(a[0]), 0, a[1] as usize, origin(a[2], a[3]), size2(a[4], a[5]),
                        buf(a[6]), a[7] as usize, a[8] as usize, (a[8] * a[5]) as usize,
                    );
                    9
                }
                op::COPY_TT => {
                    // src, dst, level, sx, sy, dx, dy, w, h
                    self.dirty(&[a[1]]);
                    self.blit(&[a[0], a[1]]).copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                        tex(a[0]), 0, a[2] as usize, origin(a[3], a[4]), size2(a[7], a[8]),
                        tex(a[1]), 0, a[2] as usize, origin(a[5], a[6]),
                    );
                    9
                }
                op::CLEAR_COLOR => {
                    self.queue_clear(a[0], Clear::Color(rgba(a[1], a[2])));
                    3
                }
                op::CLEAR_DEPTH => {
                    self.queue_clear(a[0], Clear::Depth(f64::from_bits(a[1])));
                    2
                }
                op::CLEAR_REGION => {
                    self.clear_region(a);
                    9
                }
                op::RELEASE => {
                    // The command buffer keeps its own reference until the GPU is done with it.
                    if self.pending.iter().any(|(t, _)| *t == a[0]) {
                        self.flush_clears(&[a[0]]);
                    }
                    self.clean.retain(|(t, _)| *t != a[0]);
                    if let Some(c) = &mut self.cull {
                        c.released(a[0]);
                    }
                    self.texel.retain(|k, _| k.0 != a[0]);
                    if !self.keep.is_some_and(|(d, frame)| d.spares.lock().unwrap().keep(a[0], frame)) {
                        drop(Retained::from_raw(a[0] as *mut objc2::runtime::AnyObject));
                    }
                    1
                }
                op::FREE_PIPELINE => {
                    drop(Box::from_raw(a[0] as *mut Pipeline));
                    self.bound.pipeline = 0;
                    1
                }
                op::PRESENT => {
                    self.present(a[0] as *mut Surface, a[1], a[2], a[3]);
                    4
                }
                op::TIMESTAMP => {
                    let pool = &*(a[0] as *const QueryPool);
                    pool.reset(a[1] as usize);
                    let first = matches!(self.enc, Enc::None) && self.stats.passes + self.stats.blits == 0;
                    self.stamps.push((a[0], a[1], first));
                    2
                }
                _ => panic!("rusty: unknown command {code}"),
            }
        }
    }

    fn end_encoder(&mut self) {
        match std::mem::replace(&mut self.enc, Enc::None) {
            Enc::Render(e) => e.endEncoding(),
            Enc::Blit(e) => e.endEncoding(),
            Enc::None => {}
        }
        self.bound = Bound::NONE;
        self.key = PassKey::default();
    }

    fn blit(&mut self, touches: &[u64]) -> &Obj<dyn MTLBlitCommandEncoder> {
        self.flush_clears(touches);
        if !matches!(self.enc, Enc::Blit(_)) {
            self.end_encoder();
            self.stats.blits += 1;
            self.enc = Enc::Blit(self.cb.blitCommandEncoder().expect("blit encoder"));
        }
        match &self.enc {
            Enc::Blit(e) => e,
            _ => unreachable!(),
        }
    }

    /// Clears wait until something needs the texture. Often the next pass can do it for free,
    /// and a target that is cleared every frame but never used costs nothing at all.
    unsafe fn queue_clear(&mut self, t: u64, c: Clear) {
        self.pending.retain(|(p, _)| *p != t);
        if !self.clean.contains(&(t, c)) {
            self.pending.push((t, c));
        }
    }

    /// These textures are about to be drawn on or copied to.
    fn dirty(&mut self, of: &[u64]) {
        if !self.clean.is_empty() {
            for t in of.iter().filter(|t| **t != 0) {
                let t = root(*t);
                self.clean.retain(|(c, _)| *c != t);
            }
        }
    }

    /// Does the waiting clears of these textures now, as passes of their own.
    fn flush_clears(&mut self, of: &[u64]) {
        if self.pending.is_empty() {
            return;
        }
        let of: Vec<u64> = of.iter().filter(|t| **t != 0).map(|t| root(*t)).collect();
        let (now, later): (Vec<_>, Vec<_>) = self.pending.iter().copied().partition(|(t, _)| of.contains(&root(*t)));
        if now.is_empty() {
            return;
        }
        self.pending = later;
        self.end_encoder();
        for (t, c) in now {
            if root(t) == t {
                self.clean.retain(|(c, _)| *c != t);
                self.clean.push((t, c));
            }
            let t = unsafe { tex(t) };
            for level in 0..t.mipmapLevelCount() {
                let d = MTLRenderPassDescriptor::new();
                match c {
                    Clear::Color(c) => {
                        let a = unsafe { d.colorAttachments().objectAtIndexedSubscript(0) };
                        a.setTexture(Some(t));
                        a.setLevel(level);
                        a.setLoadAction(MTLLoadAction::Clear);
                        a.setStoreAction(MTLStoreAction::Store);
                        a.setClearColor(mtl_clear(c));
                    }
                    Clear::Depth(z) => {
                        let a = d.depthAttachment();
                        a.setTexture(Some(t));
                        a.setLevel(level);
                        a.setLoadAction(MTLLoadAction::Clear);
                        a.setStoreAction(MTLStoreAction::Store);
                        a.setClearDepth(z);
                    }
                }
                self.stats.passes += 1;
                self.cb.renderCommandEncoderWithDescriptor(&d).expect("clear encoder").endEncoding();
            }
        }
    }

    /// Clears depth in the middle of a pass by drawing over it, so the pass does not have to stop.
    unsafe fn clear_depth_here(&mut self, z: f64) {
        let Enc::Render(e) = &self.enc else { return };
        let color = unsafe { tex(self.key.color[0].tex) }.pixelFormat();
        let pso = self.builtins.clear(self.dev, color, self.depth_format, false);
        let z = z as f32;
        e.setRenderPipelineState(&pso);
        e.setDepthStencilState(Some(&self.builtins.depth_write));
        e.setCullMode(MTLCullMode::None);
        e.setTriangleFillMode(MTLTriangleFillMode::Fill);
        e.setDepthBias_slopeScale_clamp(0.0, 0.0, 0.0);
        e.setScissorRect(MTLScissorRect { x: 0, y: 0, width: self.size.0 as usize, height: self.size.1 as usize });
        unsafe {
            e.setVertexBytes_length_atIndex(NonNull::from(&z).cast(), 4, 0);
            e.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
        }
        self.bound.pipeline = 0;
        self.bound.vbuf[0] = (0, 0);
        self.bound.scissor = [u64::MAX; 4];
    }

    fn wrote(&mut self, buffer: u64, at: u64, len: u64) {
        if let Some(c) = &mut self.cull {
            c.wrote(buffer, at, len);
        }
        if let Some((done, _)) = self.keep {
            crate::spare::wrote(done, buffer, at + len);
        }
    }

    /// One region's terrain, from the list the GPU just made.
    fn terrain_draw(&mut self) {
        let (Enc::Render(e), Topology::Plain(t), Some(cull)) = (&self.enc, self.topology, &self.cull) else { return };
        let (args, at, list) = cull.draw(self.group, self.phase == Phase::Second);
        unsafe {
            e.drawIndexedPrimitives_indexType_indexBuffer_indexBufferOffset_indirectBuffer_indirectBufferOffset(t, MTLIndexType::UInt32, &list, 0, &args, at);
        }
        self.stats.draws += 1;
        self.group += 1;
    }

    /// Draws what is left of some water or clouds. False if this draw was not tested.
    fn late_draw(&mut self, a: &[u64]) -> bool {
        let (Enc::Render(e), Topology::Plain(t), Some(cull), true) = (&self.enc, self.topology, &self.cull, self.late) else { return false };
        let Some((args, d)) = cull.late_draw(a.as_ptr() as usize) else { return false };
        let kind = if d.index.1 { MTLIndexType::UInt16 } else { MTLIndexType::UInt32 };
        for i in d.from..d.from + d.count {
            unsafe {
                e.drawIndexedPrimitives_indexType_indexBuffer_indexBufferOffset_indirectBuffer_indirectBufferOffset(t, kind, buf(d.index.0), 0, &args, i * 20);
            }
        }
        self.stats.draws += d.count as u32;
        true
    }

    unsafe fn begin_pass(&mut self, a: &[u64]) -> usize {
        let n = a[0] as usize;
        let mut key = PassKey { n, ..Default::default() };
        let mut clears = [None; 8];
        let mut i = 1;
        for k in 0..n {
            key.color[k] = Target { tex: a[i], level: a[i + 1] };
            if a[i + 2] != 0 {
                clears[k] = Some(rgba(a[i + 3], a[i + 4]));
            }
            i += 5;
        }
        key.depth = Target { tex: a[i], level: a[i + 1] };
        let mut depth_clear = (a[i + 2] != 0).then(|| f64::from_bits(a[i + 3]));
        i += 4;
        let (w, h) = (a[i], a[i + 1]);
        let area = [a[i + 2], a[i + 3], a[i + 4], a[i + 5]];
        i += 6;

        if self.phase == Phase::Second {
            // The first phase already did these.
            clears = [None; 8];
            depth_clear = None;
        }
        self.in_pass = true;
        let open = matches!(self.enc, Enc::Render(_)) && self.key == key;
        let mut depth_here = None;
        if !self.pending.is_empty() {
            // Clears of this pass's own targets become part of the pass.
            let folded = &mut self.stats.folded_clears;
            self.pending.retain(|(t, c)| {
                if unsafe { tex(*t) }.mipmapLevelCount() != 1 {
                    return true;
                }
                match c {
                    Clear::Color(c) => match (0..n).find(|k| key.color[*k].tex == *t) {
                        Some(k) => {
                            clears[k].get_or_insert(*c);
                        }
                        None => return true,
                    },
                    Clear::Depth(z) if key.depth.tex == *t => {
                        if open {
                            depth_here = Some(*z);
                        } else {
                            depth_clear.get_or_insert(*z);
                        }
                    }
                    _ => return true,
                }
                *folded += 1;
                false
            });
            // Anything else this pass reads or draws on has to be cleared before it starts.
            let mut need: Vec<u64> = key.color[..n].iter().map(|t| t.tex).chain([key.depth.tex]).collect();
            if !self.pending.is_empty() {
                let mut at = i;
                while at < a.len() && a[at] != op::END_PASS {
                    if a[at] == op::TEXTURE {
                        need.push(a[at + 2]);
                    }
                    at += 1 + size(&a[at..]);
                }
            }
            self.flush_clears(&need);
        }

        let no_clear = depth_clear.is_none() && clears.iter().all(|c| c.is_none());
        if no_clear && matches!(self.enc, Enc::Render(_)) && self.key == key {
            self.stats.merged += 1;
            if let Some(z) = depth_here {
                unsafe { self.clear_depth_here(z) };
            }
            self.viewport(self.size.0, self.size.1);
            self.scissor(area);
            return i;
        }
        if let Some(z) = depth_here {
            depth_clear.get_or_insert(z);
        }

        self.end_encoder();
        let targets: Vec<u64> = key.color[..n].iter().map(|t| t.tex).chain([key.depth.tex]).collect();
        self.dirty(&targets);
        let d = MTLRenderPassDescriptor::new();
        for k in 0..n {
            let t = key.color[k];
            if t.tex == 0 {
                continue;
            }
            let c = unsafe { d.colorAttachments().objectAtIndexedSubscript(k) };
            c.setTexture(Some(unsafe { tex(t.tex) }));
            c.setLevel(t.level as usize);
            c.setStoreAction(MTLStoreAction::Store);
            match clears[k] {
                Some(v) => {
                    c.setLoadAction(MTLLoadAction::Clear);
                    c.setClearColor(mtl_clear(v));
                }
                None => c.setLoadAction(MTLLoadAction::Load),
            }
        }
        self.depth_format = MTLPixelFormat::Invalid;
        if key.depth.tex != 0 {
            let t = unsafe { tex(key.depth.tex) };
            self.depth_format = t.pixelFormat();
            let c = d.depthAttachment();
            c.setTexture(Some(t));
            c.setLevel(key.depth.level as usize);
            c.setStoreAction(MTLStoreAction::Store);
            match depth_clear {
                Some(z) => {
                    c.setLoadAction(MTLLoadAction::Clear);
                    c.setClearDepth(z);
                }
                None => c.setLoadAction(MTLLoadAction::Load),
            }
            if self.depth_format == MTLPixelFormat::Depth32Float_Stencil8 {
                let s = d.stencilAttachment();
                s.setTexture(Some(t));
                s.setLevel(key.depth.level as usize);
                s.setLoadAction(MTLLoadAction::Load);
                s.setStoreAction(MTLStoreAction::Store);
            }
        }
        if let Some(p) = &mut self.profile {
            p.pass(&d, format!("{w}x{h} n{n} d{}", (key.depth.tex != 0) as u8), self.stats.draws);
        }
        let e = self.cb.renderCommandEncoderWithDescriptor(&d).expect("render encoder");
        e.setViewport(MTLViewport { originX: 0.0, originY: 0.0, width: w as f64, height: h as f64, znear: 0.0, zfar: 1.0 });
        e.setFrontFacingWinding(MTLWinding::Clockwise);
        self.stats.passes += 1;
        self.enc = Enc::Render(e);
        self.key = key;
        (self.size, self.view) = ((w, h), (w, h));
        self.scissor(area);
        i
    }

    fn viewport(&mut self, w: u64, h: u64) {
        if self.view == (w, h) {
            return;
        }
        self.view = (w, h);
        if let Enc::Render(e) = &self.enc {
            e.setViewport(MTLViewport { originX: 0.0, originY: 0.0, width: w as f64, height: h as f64, znear: 0.0, zfar: 1.0 });
        }
    }

    fn scissor(&mut self, r: [u64; 4]) {
        // Vulkan lets a scissor hang off the edge or be empty. Metal does not, so clamp it.
        let (w, h) = (self.size.0 as i64, self.size.1 as i64);
        let (x0, y0) = ((r[0] as i64).clamp(0, w), (r[1] as i64).clamp(0, h));
        let x1 = (r[0] as i64 + r[2] as i64).clamp(x0, w);
        let y1 = (r[1] as i64 + r[3] as i64).clamp(y0, h);
        let c = [x0 as u64, y0 as u64, (x1 - x0) as u64, (y1 - y0) as u64];
        if self.bound.scissor == c {
            return;
        }
        self.bound.scissor = c;
        if let Enc::Render(e) = &self.enc {
            e.setScissorRect(MTLScissorRect { x: c[0] as usize, y: c[1] as usize, width: c[2] as usize, height: c[3] as usize });
        }
    }

    unsafe fn set_pipeline(&mut self, p: u64) {
        if self.bound.pipeline == p {
            return;
        }
        let pl = unsafe { &mut *(p as *mut Pipeline) };
        let Enc::Render(e) = &self.enc else { return };
        let depth_fmt = self.depth_format;
        let wait = self.fog.as_ref().is_some_and(|f| f.wait);
        match pl.state_for(self.dev, depth_fmt, self.shape, wait) {
            Ok(s) => e.setRenderPipelineState(&s),
            Err(m) => {
                self.errors.push(m);
                return;
            }
        }
        let late = self.phase == Phase::Second && pl.cullable();
        e.setDepthStencilState(Some(if late { &pl.depth_late } else if has_depth(depth_fmt) { &pl.depth_on } else { &pl.depth_off }));
        e.setCullMode(pl.cull);
        e.setTriangleFillMode(pl.fill);
        e.setDepthBias_slopeScale_clamp(pl.bias.0, pl.bias.1, 0.0);
        self.topology = pl.topology;
        self.terrain = pl.cullable();
        self.bound.pipeline = p;
    }

    /// `at` is the slot, with bit 8 set for the vertex stage and bit 9 for the fragment stage.
    unsafe fn bind_buffer(&mut self, at: u64, b: u64, off: u64) {
        let slot = (at & 0xff) as usize;
        let Enc::Render(e) = &self.enc else { return };
        let o = off as usize;
        unsafe {
            if at & 1 << 8 != 0 {
                let cur = &mut self.bound.vbuf[slot];
                if cur.0 != b {
                    e.setVertexBuffer_offset_atIndex((b != 0).then(|| buf(b)), o, slot);
                } else if cur.1 != off {
                    e.setVertexBufferOffset_atIndex(o, slot);
                }
                *cur = (b, off);
            }
            if at & 1 << 9 != 0 {
                let cur = &mut self.bound.fbuf[slot];
                if cur.0 != b {
                    e.setFragmentBuffer_offset_atIndex((b != 0).then(|| buf(b)), o, slot);
                } else if cur.1 != off {
                    e.setFragmentBufferOffset_atIndex(o, slot);
                }
                *cur = (b, off);
            }
        }
    }

    unsafe fn bind_texture(&mut self, at: u64, t: u64, s: u64) {
        let slot = (at & 0xff) as usize;
        let Enc::Render(e) = &self.enc else { return };
        unsafe {
            let smp = (s != 0).then(|| &*(s as *const Smp));
            if at & 1 << 8 != 0 && self.bound.vtex[slot] != (t, s) {
                self.bound.vtex[slot] = (t, s);
                e.setVertexTexture_atIndex(Some(tex(t)), slot);
                e.setVertexSamplerState_atIndex(smp, slot);
            }
            if at & 1 << 9 != 0 && self.bound.ftex[slot] != (t, s) {
                self.bound.ftex[slot] = (t, s);
                e.setFragmentTexture_atIndex(Some(tex(t)), slot);
                e.setFragmentSamplerState_atIndex(smp, slot);
            }
        }
    }

    unsafe fn bind_texel(&mut self, at: u64, b: u64, off: u64, len: u64, fmt: u64) {
        let key = (b, off, len, fmt);
        if !self.texel.contains_key(&key) {
            let Some(pf) = pixel_format(fmt as u32 & 0xffff) else {
                self.errors.push(format!("texel buffer format {fmt} not supported"));
                return;
            };
            let bpp = fmt >> 16;
            let align = self.dev.minimumTextureBufferAlignmentForPixelFormat(pf) as u64;
            let row = len.next_multiple_of(align.max(bpp));
            let t = unsafe {
                let d = MTLTextureDescriptor::textureBufferDescriptorWithPixelFormat_width_resourceOptions_usage(
                    pf,
                    (len / bpp) as usize,
                    MTLResourceOptions::StorageModeShared,
                    MTLTextureUsage::ShaderRead,
                );
                buf(b).newTextureWithDescriptor_offset_bytesPerRow(&d, off as usize, row as usize)
            };
            match t {
                Some(t) => self.texel.insert(key, t),
                None => return self.errors.push("could not view a buffer as texels".into()),
            };
        }
        let p = Retained::as_ptr(&self.texel[&key]) as u64;
        unsafe { self.bind_texture(at, p, 0) };
    }

    unsafe fn draw_indexed(&mut self, count: u64, inst: u64, first: u64, base: i64, first_inst: u64) {
        if count == 0 || inst == 0 || self.bound.scissor[2] == 0 || self.bound.scissor[3] == 0 {
            return;
        }
        let Enc::Render(e) = &self.enc else { return };
        let width = if self.index.1 == MTLIndexType::UInt32 { 4 } else { 2 };
        self.stats.draws += 1;
        if let Some(t) = self.profile.as_mut().and_then(|p| p.tris.last_mut()) {
            *t += count / 3 * inst;
            let p = self.profile.as_mut().unwrap();
            if p.seen.is_some() && p.probing && p.seen_tris.len() < 8192 {
                e.setVisibilityResultMode_offset(MTLVisibilityResultMode::Boolean, p.seen_tris.len() * 8);
                p.seen_tris.push(count / 3 * inst);
            }
        }
        unsafe {
            match self.topology {
                Topology::Plain(t) => e.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset_instanceCount_baseVertex_baseInstance(
                    t, count as usize, self.index.1, buf(self.index.0), (first * width) as usize, inst as usize, base as isize, first_inst as usize,
                ),
                Topology::Fan => {
                    let src = buf(self.index.0).contents().as_ptr() as *const u8;
                    let at = |i: u64| -> u32 {
                        let p = src.add(((first + i) * width) as usize);
                        if width == 4 { (p as *const u32).read_unaligned() } else { (p as *const u16).read_unaligned() as u32 }
                    };
                    let list: Vec<u32> = (1..count.saturating_sub(1)).flat_map(|i| [at(0), at(i), at(i + 1)]).collect();
                    self.draw_list(&list, inst, base, first_inst);
                }
            }
        }
    }

    unsafe fn draw(&mut self, count: u64, inst: u64, first: u64, first_inst: u64) {
        if count == 0 || inst == 0 || self.bound.scissor[2] == 0 || self.bound.scissor[3] == 0 {
            return;
        }
        let Enc::Render(e) = &self.enc else { return };
        self.stats.draws += 1;
        unsafe {
            match self.topology {
                Topology::Plain(t) => e.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                    t, first as usize, count as usize, inst as usize, first_inst as usize,
                ),
                Topology::Fan => {
                    let list: Vec<u32> = (1..count.saturating_sub(1) as u32).flat_map(|i| [0, i, i + 1]).collect();
                    self.draw_list(&list, inst, first as i64, first_inst);
                }
            }
        }
    }

    unsafe fn draw_list(&self, list: &[u32], inst: u64, base: i64, first_inst: u64) {
        let Enc::Render(e) = &self.enc else { return };
        if list.is_empty() {
            return;
        }
        let b = unsafe {
            self.dev.newBufferWithBytes_length_options(
                NonNull::new_unchecked(list.as_ptr() as *mut c_void),
                size_of_val(list),
                MTLResourceOptions::StorageModeShared,
            )
        };
        if let Some(b) = b {
            unsafe {
                e.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset_instanceCount_baseVertex_baseInstance(
                    MTLPrimitiveType::Triangle, list.len(), MTLIndexType::UInt32, &b, 0, inst as usize, base as isize, first_inst as usize,
                );
            }
        }
    }

    unsafe fn clear_region(&mut self, a: &[u64]) {
        // color texture, rg, ba, depth texture, depth, x, y, w, h
        self.flush_clears(&[a[0], a[3]]);
        self.dirty(&[a[0], a[3]]);
        self.end_encoder();
        let (ct, dt) = unsafe { (tex(a[0]), tex(a[3])) };
        let d = MTLRenderPassDescriptor::new();
        let c = unsafe { d.colorAttachments().objectAtIndexedSubscript(0) };
        c.setTexture(Some(ct));
        c.setLoadAction(MTLLoadAction::Load);
        c.setStoreAction(MTLStoreAction::Store);
        let z = d.depthAttachment();
        z.setTexture(Some(dt));
        z.setLoadAction(MTLLoadAction::Load);
        z.setStoreAction(MTLStoreAction::Store);
        if dt.pixelFormat() == MTLPixelFormat::Depth32Float_Stencil8 {
            d.stencilAttachment().setTexture(Some(dt));
        }
        let pso = self.builtins.clear(self.dev, ct.pixelFormat(), dt.pixelFormat(), true);
        let e = self.cb.renderCommandEncoderWithDescriptor(&d).expect("clear encoder");
        self.stats.passes += 1;
        let (w, h) = (ct.width() as i64, ct.height() as i64);
        let (x, y) = ((a[5] as i64).clamp(0, w), (a[6] as i64).clamp(0, h));
        let (rw, rh) = ((a[7] as i64).clamp(0, w - x), (a[8] as i64).clamp(0, h - y));
        if rw > 0 && rh > 0 {
            let color = rgba(a[1], a[2]);
            let depth = f64::from_bits(a[4]) as f32;
            e.setScissorRect(MTLScissorRect { x: x as usize, y: y as usize, width: rw as usize, height: rh as usize });
            e.setRenderPipelineState(&pso);
            e.setDepthStencilState(Some(&self.builtins.depth_write));
            unsafe {
                e.setVertexBytes_length_atIndex(NonNull::from(&depth).cast(), 4, 0);
                e.setFragmentBytes_length_atIndex(NonNull::from(&color).cast(), 16, 0);
                e.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
            }
        }
        e.endEncoding();
    }

    unsafe fn present(&mut self, surface: *mut Surface, src: u64, w: u64, h: u64) {
        self.flush_clears(&[src]);
        self.end_encoder();
        // Grab the screen as late as possible so the wait does not hold up any drawing.
        // No surface means a replay, which draws into a spare texture instead.
        let drawable = match unsafe { surface.as_mut() } {
            Some(s) => match s.next() {
                Some(d) => Some(d),
                None => return,
            },
            None => None,
        };
        let target = drawable.as_ref().map_or_else(|| self.builtins.offscreen(self.dev, w, h), |d| d.texture());
        let d = MTLRenderPassDescriptor::new();
        let c = unsafe { d.colorAttachments().objectAtIndexedSubscript(0) };
        c.setTexture(Some(&target));
        c.setLoadAction(MTLLoadAction::DontCare);
        c.setStoreAction(MTLStoreAction::Store);
        if let Some(p) = &mut self.profile {
            p.pass(&d, "present".into(), self.stats.draws);
        }
        let e = self.cb.renderCommandEncoderWithDescriptor(&d).expect("present encoder");
        self.stats.passes += 1;
        let size = [w.min(target.width() as u64) as u32, h.min(target.height() as u64) as u32];
        let z = 0f32;
        e.setRenderPipelineState(&self.builtins.present);
        unsafe {
            e.setVertexBytes_length_atIndex(NonNull::from(&z).cast(), 4, 0);
            e.setFragmentBytes_length_atIndex(NonNull::from(&size).cast(), 8, 0);
            e.setFragmentTexture_atIndex(Some(tex(src)), 0);
            e.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
        }
        e.endEncoding();
        if let Some(d) = drawable {
            self.cb.presentDrawable(ProtocolObject::from_ref(&*d));
            self.stats.shown += 1;
        }
    }
}

fn size_after(code: u64) -> usize {
    size(&[code, 0, 0, 0])
}

/// The texture behind a view, or the texture itself.
fn root(t: u64) -> u64 {
    unsafe { tex(t) }.parentTexture().map_or(t, |p| Retained::as_ptr(&p) as *const () as u64)
}

/// Where a frame draws solid terrain, and with what.
#[derive(Default)]
struct Plan<'a> {
    passes: Vec<(usize, usize)>,
    batches: Vec<Batch<'a>>,
    globals: (u64, u64),
    cameras: Vec<Camera<'a>>,
    depth: u64,
    /// Water, glass and clouds that come after it.
    lates: Vec<Late<'a>>,
    /// Every copy that comes before the terrain is done by here.
    ready: usize,
}

impl<'a> Plan<'a> {
    unsafe fn find(w: &'a [u64]) -> Plan<'a> {
        let mut p = Plan::default();
        let (mut i, mut start, mut depth, mut vertices, mut region) = (0, 0, 0, (0, 0), [0f32; 3]);
        let (mut copied, mut any, mut fits) = (0, false, true);
        let mut pipeline: Option<&Pipeline> = None;
        let mut bound = [(0, 0); 32];
        while i < w.len() {
            let next = i + 1 + size(&w[i..]);
            let a = &w[i + 1..next];
            match w[i] {
                op::BEGIN_PASS => {
                    bound = [(0, 0); 32];
                    let at = 1 + a[0] as usize * 5;
                    // Only a plain, whole depth texture can be shrunk.
                    depth = if a[at + 1] == 0 { a[at] } else { 0 };
                    (start, any, pipeline) = (i, false, None);
                }
                op::PIPELINE => pipeline = Some(unsafe { &*(a[0] as *const Pipeline) }).filter(|p| p.cullable()),
                op::BUFFER if a[0] & 1 << 8 != 0 => bound[a[0] as usize & 31] = (a[1], a[2]),
                op::VERTEX if a[0] == 0 => vertices = (a[1], a[2]),
                op::PUSH if a[0] >= 12 => region = [a[1] as u32, (a[1] >> 32) as u32, a[2] as u32].map(f32::from_bits),
                op::MULTI_INDEXED if pipeline.is_some() => {
                    let t = pipeline.unwrap();
                    let globals = bound[t.globals_slot];
                    let camera = p.cameras.iter().position(|c| c.0 == globals).unwrap_or_else(|| {
                        p.cameras.push((globals, t.lens.as_ref()));
                        p.cameras.len() - 1
                    });
                    // Only the cameras of a pack are worked out first, so without one there can be no second.
                    fits &= globals.0 != 0 && p.cameras[camera].1.is_some() == t.lens.is_some() && (camera == 0 || p.cameras.iter().all(|c| c.1.is_some()));
                    p.globals = p.cameras[0].0;
                    fits &= vertices.1 == 0 && (p.depth == 0 || p.depth == depth);
                    (any, p.depth) = (true, depth);
                    let draws = unsafe { std::slice::from_raw_parts(a[3..].as_ptr() as *const [i32; 3], a[2] as usize) };
                    p.batches.push(Batch { buffer: vertices.0, region, draws, layout: t.layout, camera: camera as u32 });
                }
                op::END_PASS if any => {
                    p.passes.push((start, next));
                    p.ready = copied;
                    any = false;
                }
                op::COPY_BB | op::COPY_BT | op::COPY_TB | op::COPY_TT | op::COPY_EARLY | op::WROTE if p.passes.is_empty() => copied = next,
                _ => {}
            }
            i = next;
        }
        // Anything unusual between the terrain passes, or about them, and the frame is drawn plainly.
        if !fits || p.passes.windows(2).any(|v| v[0].1 != v[1].0) {
            p.batches.clear();
        }
        if !p.batches.is_empty() {
            unsafe { p.find_late(w) };
        }
        p
    }

    /// Looks for see-through draws after the solid terrain, for as long as its depth is sure to still be there.
    unsafe fn find_late(&mut self, w: &'a [u64]) {
        let Some(&(_, mut i)) = self.passes.last() else { return };
        // Buffers that get new contents after the test has already read them.
        let mut changed: Vec<u64> = vec![];
        let mut pipeline: Option<&Pipeline> = None;
        let (mut here, mut region, mut vertices, mut index) = (false, [0f32; 3], (0, 0), None);
        let mut bufs = [(0u64, 0u64); 32];
        while i < w.len() {
            let next = i + 1 + size(&w[i..]);
            let a = &w[i + 1..next];
            match w[i] {
                op::BEGIN_PASS => {
                    let at = 1 + a[0] as usize * 5;
                    here = a[at] == self.depth && a[at + 1] == 0;
                    if a[at] == self.depth && a[at + 2] != 0 {
                        return;
                    }
                    (pipeline, vertices, index) = (None, (0, 0), None);
                    bufs = [(0, 0); 32];
                }
                op::CLEAR_DEPTH if a[0] == self.depth => return,
                op::CLEAR_REGION => return,
                op::COPY_TT if a[1] == self.depth => return,
                op::COPY_BB => changed.push(a[2]),
                op::COPY_TB => changed.push(a[6]),
                op::PIPELINE => {
                    let p = unsafe { &*(a[0] as *const Pipeline) };
                    // This could push the depth back again, and then something hidden would be hidden no more.
                    if here && p.depth.1 && !matches!(p.depth.0, MTLCompareFunction::GreaterEqual | MTLCompareFunction::Greater | MTLCompareFunction::Equal) {
                        return;
                    }
                    pipeline = Some(p).filter(|p| here && p.late() && (p.terrain || p.clouds.is_some()));
                }
                op::BUFFER if a[0] & 1 << 8 != 0 => bufs[a[0] as usize & 31] = (a[1], a[2]),
                op::VERTEX if a[0] == 0 => vertices = (a[1], a[2]),
                op::INDEX => index = Some((a[0], a[1] != 1)),
                op::PUSH if a[0] >= 12 => region = [a[1] as u32, (a[1] >> 32) as u32, a[2] as u32].map(f32::from_bits),
                op::MULTI_INDEXED | op::DRAW_INDEXED => {
                    if let (Some(p), Some(index)) = (pipeline, index) {
                        let many = w[i] == op::MULTI_INDEXED;
                        let (inst, first_inst) = if many { (a[0], a[1]) } else { (a[1], a[4]) };
                        let draws: Cow<[[i32; 3]]> = if many {
                            Cow::Borrowed(unsafe { std::slice::from_raw_parts(a[3..].as_ptr() as *const [i32; 3], a[2] as usize) })
                        } else {
                            Cow::Owned(vec![[a[2] as i32, a[0] as i32, a[3] as i32]])
                        };
                        let what = if p.terrain {
                            (vertices.1 == 0 && bufs[p.globals_slot] == self.globals).then_some(What::Water(vertices.0, region))
                        } else {
                            p.clouds.map(|c| What::Clouds(c.map(|slot| bufs[slot])))
                        };
                        let reads = |b: u64| b != 0 && !changed.contains(&b);
                        let safe = reads(index.0)
                            && match &what {
                                Some(What::Water(v, _)) => reads(*v),
                                Some(What::Clouds(c)) => c.iter().all(|c| reads(c.0)),
                                None => false,
                            };
                        if inst == 1 && first_inst == 0 && safe {
                            self.lates.push(Late { what: what.unwrap(), index, draws, word: a.as_ptr() as usize });
                        }
                    }
                }
                _ => {}
            }
            i = next;
        }
    }
}

/// Only here so the range type is used in one spot.
pub fn range(start: u64, len: u64) -> NSRange {
    NSRange::new(start as usize, len as usize)
}
