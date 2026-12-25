//! Saves one real frame to a file and plays it back, so ideas can be timed in seconds without the game.
//!
//! RUSTY_CAPTURE=file turns it on, and the frame after `file.go` appears gets saved.
use crate::encoder::op;
use crate::*;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::OnceLock;

pub enum Made {
    Buffer(u64),
    Texture([u32; 6]),
    View(u64, [u32; 3]),
    Sampler([u32; 6]),
    Pipeline(Vec<u64>, String, String),
}

fn path() -> Option<&'static PathBuf> {
    static P: OnceLock<Option<PathBuf>> = OnceLock::new();
    P.get_or_init(|| std::env::var_os("RUSTY_CAPTURE").map(PathBuf::from)).as_ref()
}
static MADE: Mutex<BTreeMap<u64, Made>> = Mutex::new(BTreeMap::new());

pub fn note(handle: u64, what: impl FnOnce() -> Made) {
    if handle != 0 && path().is_some() {
        MADE.lock().unwrap().insert(handle, what());
    }
}

/// Calls `f` on every word that is a handle.
pub fn visit(w: &mut [u64], f: &mut dyn FnMut(&mut u64)) {
    let mut i = 0;
    while i < w.len() {
        let c = w[i];
        let a = &mut w[i + 1..];
        i += 1 + match c {
            op::BEGIN_PASS => {
                let n = a[0] as usize;
                (0..=n).for_each(|k| f(&mut a[1 + k * 5]));
                1 + n * 5 + 4 + 6
            }
            op::END_PASS => 0,
            op::PIPELINE | op::RELEASE | op::FREE_PIPELINE => {
                f(&mut a[0]);
                1
            }
            op::BUFFER | op::VERTEX => {
                f(&mut a[1]);
                3
            }
            op::TEXTURE => {
                f(&mut a[1]);
                f(&mut a[2]);
                3
            }
            op::TEXEL => {
                f(&mut a[1]);
                5
            }
            op::SCISSOR => 4,
            op::VIEWPORT => 2,
            op::MIPMAPS => {
                f(&mut a[0]);
                1
            }
            op::INDEX => {
                f(&mut a[0]);
                2
            }
            op::DRAW_INDEXED => 5,
            op::DRAW => 4,
            op::MULTI_INDEXED => 3 + (a[2] as usize * 12).div_ceil(8),
            op::MULTI => 3 + a[2] as usize,
            op::INDEXED_INDIRECT | op::INDIRECT => {
                f(&mut a[0]);
                3
            }
            op::PUSH => 1 + (a[0] as usize).div_ceil(8),
            op::WROTE => {
                f(&mut a[0]);
                3
            }
            op::COPY_BB | op::COPY_EARLY => {
                f(&mut a[0]);
                f(&mut a[2]);
                5
            }
            op::COPY_BT => {
                f(&mut a[0]);
                f(&mut a[3]);
                10
            }
            op::COPY_TB => {
                f(&mut a[0]);
                f(&mut a[6]);
                9
            }
            op::COPY_TT => {
                f(&mut a[0]);
                f(&mut a[1]);
                9
            }
            op::CLEAR_COLOR => {
                f(&mut a[0]);
                3
            }
            op::CLEAR_DEPTH => {
                f(&mut a[0]);
                2
            }
            op::CLEAR_REGION => {
                f(&mut a[0]);
                f(&mut a[3]);
                9
            }
            op::PRESENT => {
                f(&mut a[1]);
                4
            }
            op::TIMESTAMP => 2,
            _ => panic!("rusty: unknown command {c}"),
        };
    }
}

fn levels(t: &ProtocolObject<dyn MTLTexture>, bpp: usize) -> Vec<(usize, usize, usize, usize, usize)> {
    let slices = if t.textureType() == MTLTextureType::TypeCube { 6 } else { t.arrayLength() };
    let mut out = vec![];
    for s in 0..slices {
        for l in 0..t.mipmapLevelCount() {
            let (w, h) = ((t.width() >> l).max(1), (t.height() >> l).max(1));
            out.push((s, l, w, h, w * bpp));
        }
    }
    out
}

fn bytes_per_pixel(f: MTLPixelFormat) -> usize {
    match f {
        MTLPixelFormat::R8Unorm | MTLPixelFormat::R8Sint | MTLPixelFormat::R8Uint => 1,
        MTLPixelFormat::RG8Unorm | MTLPixelFormat::R16Float => 2,
        MTLPixelFormat::RGBA16Float => 8,
        MTLPixelFormat::RGBA32Float => 16,
        _ => 4,
    }
}

/// Copies a texture to or from plain memory.
fn move_texture(e: &Engine, t: u64, data: Option<&[u8]>) -> Vec<u8> {
    let t = unsafe { &*(t as *const ProtocolObject<dyn MTLTexture>) };
    let all = levels(t, bytes_per_pixel(t.pixelFormat()));
    let total: usize = all.iter().map(|l| l.4 * l.3).sum();
    let b = e.dev.newBufferWithLength_options(total, MTLResourceOptions::StorageModeShared).unwrap();
    let p = b.contents().as_ptr() as *mut u8;
    if let Some(d) = data {
        unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), p, total) };
    }
    let cb = e.queue.commandBuffer().unwrap();
    let enc = cb.blitCommandEncoder().unwrap();
    let mut at = 0;
    for (s, l, w, h, row) in all {
        let (o, size) = (MTLOrigin { x: 0, y: 0, z: 0 }, MTLSize { width: w, height: h, depth: 1 });
        unsafe {
            if data.is_some() {
                enc.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(&b, at, row, row * h, size, t, s, l, o);
            } else {
                enc.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(t, s, l, o, size, &b, at, row, row * h);
            }
        }
        at += row * h;
    }
    enc.endEncoding();
    cb.commit();
    cb.waitUntilCompleted();
    unsafe { std::slice::from_raw_parts(p, total) }.to_vec()
}

struct Out(Vec<u8>);
impl Out {
    fn n(&mut self, v: u64) {
        self.0.extend(v.to_le_bytes());
    }
    fn b(&mut self, v: &[u8]) {
        self.n(v.len() as u64);
        self.0.extend(v);
    }
}

pub fn maybe_save(e: &Engine, words: &[u64]) {
    let Some(p) = path() else { return };
    let go = PathBuf::from(format!("{}.go", p.display()));
    if !go.exists() {
        return;
    }
    let _ = std::fs::remove_file(go);
    wait(&e.done, e.submitted, Duration::from_secs(5));
    let mut w = words.to_vec();
    let made = MADE.lock().unwrap();
    let mut used = BTreeMap::new();
    visit(&mut w, &mut |h| {
        if let Some(m) = made.get(h) {
            if let Made::View(parent, _) = m {
                used.insert(*parent, ());
            }
            used.insert(*h, ());
        }
    });
    let mut o = Out(vec![]);
    o.n(used.len() as u64);
    // Views come last, so what they look at already exists.
    let views_last = |h: &&u64| matches!(made.get(h), Some(Made::View(..)));
    let order: Vec<u64> = used.keys().filter(|h| !views_last(h)).chain(used.keys().filter(views_last)).copied().collect();
    for h in order {
        o.n(h);
        match &made[&h] {
            Made::Buffer(len) => {
                o.n(0);
                let b = unsafe { &*(h as *const ProtocolObject<dyn MTLBuffer>) };
                o.b(unsafe { std::slice::from_raw_parts(b.contents().as_ptr() as *const u8, *len as usize) });
            }
            Made::Texture(d) => {
                o.n(1);
                d.iter().for_each(|v| o.n(*v as u64));
                o.b(&move_texture(e, h, None));
            }
            Made::View(parent, d) => {
                o.n(2);
                o.n(*parent);
                d.iter().for_each(|v| o.n(*v as u64));
            }
            Made::Sampler(d) => {
                o.n(3);
                d.iter().for_each(|v| o.n(*v as u64));
            }
            Made::Pipeline(d, v, f) => {
                o.n(4);
                o.b(&d.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>());
                o.b(v.as_bytes());
                o.b(f.as_bytes());
            }
        }
    }
    o.b(&w.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>());
    let ok = std::fs::write(p, &o.0).is_ok();
    println!("[capture] {} objects, {} words, {} MB, saved {ok}", used.len(), w.len(), o.0.len() >> 20);
}

struct In<'a>(&'a [u8]);
impl<'a> In<'a> {
    fn n(&mut self) -> u64 {
        let (a, b) = self.0.split_at(8);
        self.0 = b;
        u64::from_le_bytes(a.try_into().unwrap())
    }
    fn b(&mut self) -> &'a [u8] {
        let n = self.n() as usize;
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn words(&mut self) -> Vec<u64> {
        self.b().chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect()
    }
}

/// A saved frame, loaded back onto the GPU, with one word list per shader variant.
pub struct Replay {
    pub engine: Box<Engine>,
    pub words: Vec<Vec<u64>>,
}

/// Can swap a pipeline's shaders before they are built: (variant, vertex, fragment).
pub type Rewrite<'a> = &'a dyn Fn(usize, &str, &str) -> (String, String);

impl Replay {
    pub fn load(file: &str, variants: usize, rewrite: Rewrite) -> Replay {
        let raw = std::fs::read(file).expect("capture file");
        let mut r = In(&raw);
        let e = Box::new(Engine::new().expect("a GPU"));
        let mut map: HashMap<u64, Vec<u64>> = HashMap::new();
        for _ in 0..r.n() {
            let old = r.n();
            let new = match r.n() {
                0 => {
                    let d = r.b();
                    let (h, p) = new_buffer(&e.dev, d.len() as u64);
                    unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), p as *mut u8, d.len()) };
                    vec![h]
                }
                1 => {
                    let d: [u32; 6] = std::array::from_fn(|_| r.n() as u32);
                    let h = new_texture(&e.dev, &e.done, d);
                    move_texture(&e, h, Some(r.b()));
                    vec![h]
                }
                2 => {
                    let parent = map[&r.n()][0];
                    let d: [u32; 3] = std::array::from_fn(|_| r.n() as u32);
                    vec![unsafe { rusty_view(parent, d[0], d[1], d[2]) }]
                }
                3 => {
                    let d: [u32; 5] = std::array::from_fn(|_| r.n() as u32);
                    vec![new_sampler(&e.dev, d, f32::from_bits(r.n() as u32))]
                }
                _ => {
                    let w = r.words();
                    let (v, f) = (std::str::from_utf8(r.b()).unwrap(), std::str::from_utf8(r.b()).unwrap());
                    (0..variants)
                        .map(|k| {
                            let (v, f) = rewrite(k, v, f);
                            let p = new_pipeline(&e.dev, &e.done, &w, &v, &f);
                            assert!(!p.is_null(), "{:?}", e.done.errors);
                            p as u64
                        })
                        .collect()
                }
            };
            map.insert(old, new);
        }
        let saved = r.words();
        let words = (0..variants).map(|k| Self::prepare(&saved, &|h| map.get(&h).map_or(0, |v| v[k.min(v.len() - 1)]))).collect();
        Replay { engine: e, words }
    }

    fn prepare(saved: &[u64], find: &dyn Fn(u64) -> u64) -> Vec<u64> {
        let mut words = saved.to_vec();
        visit(&mut words, &mut |h| *h = find(*h));
        // Things that only make sense inside the game: letting go of objects, timers, the real screen.
        let mut keep = vec![];
        let mut i = 0;
        while i < words.len() {
            let n = 1 + size(&words[i..]);
            let mut one = words[i..i + n].to_vec();
            match one[0] {
                op::PRESENT => one[1] = 0,
                // Captures from before these commands existed.
                op::COPY_BB => one[0] = op::COPY_EARLY,
                _ => {}
            }
            if ![op::RELEASE, op::FREE_PIPELINE, op::TIMESTAMP].contains(&one[0]) {
                keep.extend(one);
            }
            i += n;
        }
        keep
    }

    /// Plays the frame `n` times the way the game would, and returns milliseconds per frame.
    pub fn time(&mut self, variant: usize, n: u32) -> f64 {
        let e = &mut *self.engine;
        let begin = Instant::now();
        for _ in 0..n {
            let i = submit(e, &self.words[variant]);
            wait(&e.done, i - 1, Duration::from_secs(5));
        }
        wait(&e.done, e.submitted, Duration::from_secs(5));
        for m in e.done.errors.lock().unwrap().drain(..) {
            println!("ERROR {m}");
        }
        begin.elapsed().as_secs_f64() * 1e3 / n as f64
    }

    /// The finished picture: width, height, BGRA.
    pub fn picture(&self) -> (usize, usize, Vec<u8>) {
        let t = self.engine.builtins.offscreen.as_ref().expect("nothing presented");
        (t.width(), t.height(), move_texture(&self.engine, Retained::as_ptr(t) as *const () as u64, None))
    }
}

/// Changes the draws of a frame: gets each {first index, index count, base vertex} list.
pub fn edit_draws(words: &mut [u64], f: &mut dyn FnMut(&mut [[i32; 3]])) {
    let mut i = 0;
    while i < words.len() {
        let n = 1 + size(&words[i..]);
        if words[i] == op::MULTI_INDEXED {
            let count = words[i + 3] as usize;
            f(unsafe { std::slice::from_raw_parts_mut(words[i + 4..].as_mut_ptr() as *mut [i32; 3], count) });
        }
        i += n;
    }
}

/// Lets the lab change the index count of every single (not batched) indexed draw.
pub fn edit_indexed(words: &mut [u64], f: &mut dyn FnMut(&mut u64)) {
    let mut i = 0;
    while i < words.len() {
        let n = 1 + size(&words[i..]);
        if words[i] == op::DRAW_INDEXED {
            f(&mut words[i + 1]);
        }
        i += n;
    }
}

/// How many words follow the command at the start of `w`.
pub fn size(w: &[u64]) -> usize {
    let a = &w[1..];
    match w[0] {
        op::BEGIN_PASS => a[0] as usize * 5 + 11,
        op::END_PASS => 0,
        op::PIPELINE | op::RELEASE | op::FREE_PIPELINE | op::MIPMAPS => 1,
        op::INDEX | op::CLEAR_DEPTH | op::TIMESTAMP | op::VIEWPORT => 2,
        op::BUFFER | op::VERTEX | op::TEXTURE | op::INDEXED_INDIRECT | op::INDIRECT | op::CLEAR_COLOR | op::WROTE => 3,
        op::SCISSOR | op::DRAW | op::PRESENT => 4,
        op::TEXEL | op::DRAW_INDEXED | op::COPY_BB | op::COPY_EARLY => 5,
        op::COPY_TB | op::COPY_TT | op::CLEAR_REGION => 9,
        op::COPY_BT => 10,
        op::MULTI_INDEXED => 3 + (a[2] as usize * 12).div_ceil(8),
        op::MULTI => 3 + a[2] as usize,
        op::PUSH => 1 + (a[0] as usize).div_ceil(8),
        c => panic!("rusty: unknown command {c}"),
    }
}

pub fn describe(file: &str) {
    let lab = Replay::load(file, 1, &|_, v, f| (v.into(), f.into()));
    let w = &lab.words[0];
    let mut i = 0;
    let (mut multi, mut draws) = (0, 0);
    while i < w.len() {
        let a = &w[i + 1..];
        match w[i] {
            op::MULTI_INDEXED => {
                multi += 1;
                draws += a[2];
            }
            op::BUFFER if std::env::var_os("BUFFERS").is_some() && a[0] & 1 << 8 != 0 => println!("    buffer slot {} is {:x} at {}", a[0] & 0xff, a[1] & 0xfffff, a[2]),
            op::VERTEX if std::env::var_os("BUFFERS").is_some() && a[2] != 0 => println!("    vertices {} of {:x} at {}", a[0], a[1] & 0xfffff, a[2]),
            op::PUSH | op::VERTEX | op::BUFFER | op::TEXTURE | op::TEXEL | op::INDEX | op::SCISSOR | op::VIEWPORT => {}
            c => {
                if multi > 0 {
                    println!("    {multi} regions, {draws} terrain draws");
                    (multi, draws) = (0, 0);
                }
                match c {
                    op::BEGIN_PASS => {
                        let n = a[0] as usize;
                        let d = 1 + n * 5;
                        let clears: Vec<bool> = (0..n).map(|k| a[3 + k * 5] != 0).collect();
                        println!("PASS color {:x} clear {clears:?} depth {:x} clear {} {}  {}x{} area {:?}", a[1] & 0xfffff, a[d] & 0xfffff, a[d + 2], f64::from_bits(a[d + 3]), a[d + 4], a[d + 5], &a[d + 6..d + 10]);
                    }
                    op::PIPELINE => {
                        let p = unsafe { &*(a[0] as *const Pipeline) };
                        println!("  pipeline {}", p.describe());
                    }
                    op::DRAW_INDEXED => println!("    draw indexed {} x{}", a[0], a[1]),
                    op::DRAW => println!("    draw {} x{}", a[0], a[1]),
                    op::CLEAR_COLOR => println!("CLEAR color {:x}", a[0] & 0xfffff),
                    op::CLEAR_DEPTH => println!("CLEAR depth {:x} to {}", a[0] & 0xfffff, f64::from_bits(a[1])),
                    op::COPY_BB => println!("COPY buffer to buffer {}", a[4]),
                    op::COPY_BT => println!("COPY to texture {}x{}", a[8], a[9]),
                    op::COPY_TT => println!("COPY texture {:x} to {:x} {}x{}", a[0] & 0xfffff, a[1] & 0xfffff, a[7], a[8]),
                    op::PRESENT => println!("PRESENT {:x}", a[1] & 0xfffff),
                    op::END_PASS => {}
                    c => println!("op {c}"),
                }
            }
        }
        i += 1 + size(&w[i..]);
    }
}
