//! Rusty: a Metal graphics engine for Minecraft.
//!
//! Java never calls Metal. It writes a frame as a flat list of 64 bit words and hands the whole
//! list over once per submit, so the cost of crossing from Java to native is paid once, not per draw.
#![allow(clippy::missing_safety_doc)]

pub mod capture;
mod cull;
mod probe;
mod spare;
mod encoder;
mod fog;
mod formats;
mod pipeline;
mod profile;
mod surface;
mod verify;
mod worker;

use block2::RcBlock;
use encoder::{range, Frame, Stats};
use formats::pixel_format;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::ProtocolObject;
use objc2_metal::*;
use pipeline::{Builtins, Pipeline};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use surface::Surface;
pub use worker::Rusty;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {}
#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    fn CACurrentMediaTime() -> f64;
}

pub type Obj<T> = Retained<ProtocolObject<T>>;
pub type Dev = ProtocolObject<dyn MTLDevice>;

/// Frames the GPU has finished, shared with Metal's completion callback.
#[derive(Default)]
struct Done {
    index: Mutex<u64>,
    bell: Condvar,
    errors: Mutex<Vec<String>>,
    stats: Mutex<Stats>,
    gpu_ns: AtomicI64,
    encode_ns: AtomicI64,
    wait_ns: AtomicI64,
    spares: Mutex<spare::Spares>,
}
impl Done {
    fn problem(&self, m: String) {
        self.errors.lock().unwrap().push(m);
    }
}

pub struct QueryPool(Vec<AtomicI64>);
impl QueryPool {
    pub fn reset(&self, i: usize) {
        self.0[i].store(-1, Ordering::Release);
    }
}

pub struct Engine {
    dev: Obj<dyn MTLDevice>,
    queue: Obj<dyn MTLCommandQueue>,
    builtins: Builtins,
    done: Arc<Done>,
    submitted: u64,
    stats: Stats,
    pending: Vec<(u64, encoder::Clear)>,
    clean: Vec<(u64, encoder::Clear)>,
    pub cull: Option<cull::Culler>,
    pub fog: fog::Fog,
    verify: Option<verify::Verify>,
}

fn own<T: ?Sized>(o: Option<Obj<T>>) -> u64 {
    o.map_or(0, |o| Retained::into_raw(o) as *mut () as u64)
}

/// Everything a frame needs. Only one thread at a time works with it.
impl Engine {
    pub fn new() -> Option<Engine> {
        let dev = MTLCreateSystemDefaultDevice()?;
        let queue = dev.newCommandQueue()?;
        let builtins = Builtins::new(&dev).map_err(|e| eprintln!("[Rusty] {e}")).ok()?;
        let cull = match cull::Culler::new(&dev) {
            _ if std::env::var_os("RUSTY_NO_CULL").is_some() => None,
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("[Rusty] no culling: {e}");
                None
            }
        };
        let done: Arc<Done> = Arc::default();
        done.spares.lock().unwrap().set_up(&dev, &queue);
        Some(Engine {
            cull,
            fog: fog::Fog::new(),
            verify: verify::Verify::new(),
            pending: vec![],
            clean: vec![],
            dev,
            queue,
            builtins,
            done,
            submitted: 0,
            stats: Stats::default(),
        })
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rusty_init() -> *mut Rusty {
    Engine::new().map_or(std::ptr::null_mut(), |e| Box::into_raw(Box::new(Rusty::new(e))))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_shutdown(r: *mut Rusty) {
    let r = unsafe { Box::from_raw(r) };
    r.idle();
    wait(&r.done, r.sent(), Duration::from_secs(5));
}

fn copy_out(s: &str, out: *mut u8, cap: usize) -> usize {
    let n = s.len().min(cap);
    unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), out, n) };
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_device_name(e: &Rusty, out: *mut u8, cap: usize) -> usize {
    copy_out(&e.dev.name().to_string(), out, cap)
}

/// Takes the oldest problem that has not been reported yet. 0 means nothing went wrong.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_next_error(e: &Rusty, out: *mut u8, cap: usize) -> usize {
    let mut errors = e.done.errors.lock().unwrap();
    if errors.is_empty() { 0 } else { copy_out(&errors.remove(0), out, cap) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_buffer(e: &Rusty, len: u64, contents: *mut u64) -> u64 {
    let (h, at) = big_buffer(e, len).unwrap_or_else(|| new_buffer(&e.dev, len));
    unsafe { *contents = at };
    h
}

/// None if it is not big, and nothing special has to happen.
fn big_buffer(e: &Rusty, len: u64) -> Option<(u64, u64)> {
    let len = len.next_multiple_of(256);
    if !spare::is_big(len as usize) {
        return None;
    }
    let finished = *e.done.index.lock().unwrap();
    let old = e.done.spares.lock().unwrap().take(len as usize, finished);
    if watch() {
        eprintln!("[watch] {} MB, {}", len >> 20, match old { Some((_, true)) => "ready", Some(_) => "reused", None => "new" });
    }
    if let Some((h, _)) = old {
        capture::note(h, || capture::Made::Buffer(len));
        return Some((h, unsafe { &*(h as *const ProtocolObject<dyn MTLBuffer>) }.contents().as_ptr() as u64));
    }
    let (h, at) = new_buffer(&e.dev, len);
    if h != 0 {
        e.done.spares.lock().unwrap().made(h, len as usize, finished);
    }
    Some((h, at))
}

/// The buffer, and where its contents are.
fn new_buffer(dev: &Dev, len: u64) -> (u64, u64) {
    // Rounded up so any buffer can also be viewed as texels.
    let len = len.max(16).next_multiple_of(256) as usize;
    let began = Instant::now();
    let b = dev.newBufferWithLength_options(len, MTLResourceOptions::StorageModeShared);
    if watch() && len > 4 << 20 {
        eprintln!("[watch] new buffer of {} MB took {:.1} ms", len >> 20, began.elapsed().as_secs_f64() * 1e3);
    }
    let at = b.as_ref().map_or(0, |b| b.contents().as_ptr() as u64);
    let h = own(b);
    capture::note(h, || capture::Made::Buffer(len as u64));
    (h, at)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_texture(
    e: &Rusty, fmt: u32, w: u32, h: u32, layers: u32, mips: u32, cube: u32, _attach: u32,
) -> u64 {
    // Clears are done as render passes, so every texture has to allow being a target, asked for or not.
    new_texture(&e.dev, &e.done, [fmt, w, h, layers, mips, cube])
}

fn new_texture(dev: &Dev, done: &Done, [fmt, w, h, layers, mips, cube]: [u32; 6]) -> u64 {
    let Some(pf) = pixel_format(fmt) else {
        done.problem(format!("texture format {fmt} is not supported on Apple GPUs"));
        return 0;
    };
    let height = h;
    let d = MTLTextureDescriptor::new();
    unsafe {
        d.setWidth(w as usize);
        d.setHeight(h as usize);
        d.setMipmapLevelCount(mips as usize);
        if cube != 0 {
            d.setTextureType(MTLTextureType::TypeCube);
        } else if layers > 1 {
            d.setTextureType(MTLTextureType::Type2DArray);
            d.setArrayLength(layers as usize);
        }
    }
    d.setPixelFormat(pf);
    d.setStorageMode(MTLStorageMode::Private);
    d.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::RenderTarget);
    let h = own(dev.newTextureWithDescriptor(&d));
    capture::note(h, || capture::Made::Texture([fmt, w, height, layers, mips, cube]));
    h
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_view(t: u64, base: u32, mips: u32, cube: u32) -> u64 {
    let parent = t;
    let t = unsafe { &*(t as *const ProtocolObject<dyn MTLTexture>) };
    let (kind, layers) = if cube == 1 { (MTLTextureType::TypeCube, 6) } else { (MTLTextureType::Type2D, 1) };
    let (levels, slices) = (range(base as u64, mips as u64), range(0, layers));
    let h = own(unsafe {
        if cube == 2 {
            // Letters are stored as one number per pixel, and shader packs want it in all four channels.
            let red = MTLTextureSwizzle::Red;
            let all = MTLTextureSwizzleChannels { red, green: red, blue: red, alpha: red };
            t.newTextureViewWithPixelFormat_textureType_levels_slices_swizzle(t.pixelFormat(), kind, levels, slices, all)
        } else {
            t.newTextureViewWithPixelFormat_textureType_levels_slices(t.pixelFormat(), kind, levels, slices)
        }
    });
    capture::note(h, || capture::Made::View(parent, [base, mips, cube]));
    h
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_retain(o: u64) {
    unsafe { std::mem::forget(Retained::retain(o as *mut objc2::runtime::AnyObject)) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_sampler(e: &Rusty, u: u32, v: u32, min: u32, mag: u32, aniso: u32, max_lod: f32) -> u64 {
    new_sampler(&e.dev, [u, v, min, mag, aniso], max_lod)
}

/// Clamps to the edge and compares depth instead of reading it, for shadows. In place of an address mode.
const COMPARE: u32 = 100;

fn new_sampler(dev: &Dev, [u, v, min, mag, aniso]: [u32; 5], max_lod: f32) -> u64 {
    let addr = |a| if a == 0 { MTLSamplerAddressMode::Repeat } else { MTLSamplerAddressMode::ClampToEdge };
    let filt = |f| if f == 1 { MTLSamplerMinMagFilter::Linear } else { MTLSamplerMinMagFilter::Nearest };
    let d = MTLSamplerDescriptor::new();
    d.setSAddressMode(addr(u));
    d.setTAddressMode(addr(v));
    d.setMinFilter(filt(min));
    d.setMagFilter(filt(mag));
    d.setMipFilter(if max_lod > 0.25 { MTLSamplerMipFilter::Linear } else { MTLSamplerMipFilter::Nearest });
    d.setLodMinClamp(0.0);
    d.setLodMaxClamp(max_lod.max(0.25));
    d.setMaxAnisotropy(aniso.clamp(1, 16) as usize);
    if u == COMPARE {
        d.setCompareFunction(MTLCompareFunction::LessEqual);
        d.setMipFilter(MTLSamplerMipFilter::NotMipmapped);
    }
    let h = own(dev.newSamplerStateWithDescriptor(&d));
    capture::note(h, || capture::Made::Sampler([u, v, min, mag, aniso, max_lod.to_bits()]));
    h
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_pipeline(
    e: &Rusty, words: *const u64, n: usize, vs: *const u8, vs_len: usize, fs: *const u8, fs_len: usize,
) -> *mut Pipeline {
    let (words, vs, fs) = unsafe {
        (
            std::slice::from_raw_parts(words, n),
            std::str::from_utf8_unchecked(std::slice::from_raw_parts(vs, vs_len)),
            std::str::from_utf8_unchecked(std::slice::from_raw_parts(fs, fs_len)),
        )
    };
    new_pipeline(&e.dev, &e.done, words, vs, fs)
}

fn new_pipeline(dev: &Dev, done: &Done, words: &[u64], vs: &str, fs: &str) -> *mut Pipeline {
    autoreleasepool(|_| match Pipeline::new(dev, words, vs, fs) {
        Ok(p) => {
            let p = Box::into_raw(Box::new(p));
            capture::note(p as u64, || capture::Made::Pipeline(words.to_vec(), vs.into(), fs.into()));
            p
        }
        Err(m) => {
            done.problem(m);
            std::ptr::null_mut()
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_surface(e: &Rusty, window: u64) -> *mut Surface {
    unsafe { Surface::new(&e.dev, window) }.map_or(std::ptr::null_mut(), |s| Box::into_raw(Box::new(s)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_surface_configure(e: &Rusty, s: *mut Surface, w: u32, h: u32, vsync: u32) {
    // The last frame may still be asking this surface for a screen buffer.
    e.idle();
    unsafe { (*s).configure(w, h, vsync != 0) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_surface_free(e: &Rusty, s: *mut Surface) {
    e.idle();
    drop(unsafe { Box::from_raw(s) });
}

#[unsafe(no_mangle)]
pub extern "C" fn rusty_query_pool(n: u32) -> *mut QueryPool {
    Box::into_raw(Box::new(QueryPool((0..n).map(|_| AtomicI64::new(-1)).collect())))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_query_get(p: &QueryPool, i: u32) -> i64 {
    p.0[i as usize].load(Ordering::Acquire)
}

/// Switches one part on or off. The numbers are the order of Part.java.
#[unsafe(no_mangle)]
pub extern "C" fn rusty_set(r: &Rusty, part: u32, on: u32) {
    let on = on != 0;
    if part == 5 {
        return r.own_thread(on);
    }
    let e = &mut *r.engine();
    match part {
        0 | 3 | 4 => {
            if let Some(c) = &mut e.cull {
                *[&mut c.solid, &mut c.water, &mut c.clouds][part.saturating_sub(2) as usize] = on;
            }
        }
        1 => e.fog.off = !on,
        2 => surface::NEVER_WAIT.store(on, Ordering::Relaxed),
        _ => {}
    }
}

/// Whether this GPU can blend neighbouring pixels of 32 bit float textures.
#[unsafe(no_mangle)]
pub extern "C" fn rusty_smooth_floats(e: &Rusty) -> u32 {
    e.dev.supports32BitFloatFiltering() as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn rusty_now() -> i64 {
    (unsafe { CACurrentMediaTime() } * 1e9) as i64
}

/// Takes one frame of commands, to be sent to the GPU. Returns its number, for `rusty_wait`. The words must stay as
/// they are until that frame is finished.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_submit(r: &Rusty, words: *const u64, n: usize) -> u64 {
    unsafe { r.send(words, n) }
}

/// Runs one frame of commands and sends it to the GPU. Returns its number.
fn submit(e: &mut Engine, words: &[u64]) -> u64 {
    let index = run(e, words);
    *e.done.stats.lock().unwrap() = e.stats;
    index
}

/// RUSTY_WATCH tells about big buffers, big copies and slow frames.
pub(crate) fn watch() -> bool {
    static W: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *W.get_or_init(|| std::env::var_os("RUSTY_WATCH").is_some())
}

fn run(e: &mut Engine, words: &[u64]) -> u64 {
    capture::maybe_save(e, words);
    if let Some(mut v) = e.verify.take() {
        wait(&e.done, e.submitted, Duration::from_secs(5));
        let done = autoreleasepool(|_| v.frame(e, words));
        e.verify = Some(v);
        if done {
            // Verified frames are finished by the time they return.
            e.submitted += 1;
            *e.done.index.lock().unwrap() = e.submitted;
            return e.submitted;
        }
    }
    autoreleasepool(|_| {
        let began = Instant::now();
        let cb = e.queue.commandBuffer().expect("command buffer");
        let before = e.queue.commandBuffer().expect("command buffer");
        before.enqueue();
        let mut f = Frame::new(&e.dev, &mut e.builtins, e.cull.as_mut(), before.clone(), cb.clone(), std::mem::take(&mut e.pending), std::mem::take(&mut e.clean));
        f.fog = Some(&mut e.fog);
        f.keep = Some((&e.done, e.submitted + 1));
        unsafe { f.run(words) };
        before.commit();
        e.done.spares.lock().unwrap().offer(*e.done.index.lock().unwrap());
        let (pending, clean) = (std::mem::take(&mut f.pending), std::mem::take(&mut f.clean));
        let stamps = std::mem::take(&mut f.stamps);
        e.stats = f.stats;
        let errors = std::mem::take(&mut f.errors);
        let profile = std::cell::Cell::new(f.profile.take());
        drop(f);
        (e.pending, e.clean) = (pending, clean);
        if !errors.is_empty() {
            e.done.errors.lock().unwrap().extend(errors);
        }
        e.submitted += 1;
        let (index, done, first) = (e.submitted, e.done.clone(), before.clone());
        let block = RcBlock::new(move |cb: std::ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
            let cb = unsafe { cb.as_ref() };
            let (start, end) = ((cb.GPUStartTime() * 1e9) as i64, (cb.GPUEndTime() * 1e9) as i64);
            for &(pool, i, first) in &stamps {
                let pool = unsafe { &*(pool as *const QueryPool) };
                pool.0[i as usize].store(if first { start } else { end }, Ordering::Release);
            }
            done.gpu_ns.store(end - start, Ordering::Relaxed);
            if watch() {
                let early = ((first.GPUEndTime() - first.GPUStartTime()) * 1e3, (cb.GPUStartTime() - first.GPUEndTime()) * 1e3);
                if early.0 + early.1 > 8.0 || end - start > 20_000_000 {
                    eprintln!("[watch] frame {index}: early copies {:.1} ms, then a gap of {:.1} ms, then the frame {:.1} ms", early.0, early.1, (end - start) as f64 / 1e6);
                }
            }
            if let Some(p) = profile.take() {
                p.finish(done.encode_ns.load(Ordering::Relaxed) as f64);
            }
            if let Some(err) = cb.error() {
                done.errors.lock().unwrap().push(format!("GPU: {}", err.localizedDescription()));
            }
            *done.index.lock().unwrap() = index;
            done.bell.notify_all();
        });
        unsafe { cb.addCompletedHandler(RcBlock::as_ptr(&block)) };
        cb.commit();
        e.done.encode_ns.store(began.elapsed().as_nanos() as i64, Ordering::Relaxed);
        index
    })
}

fn wait(done: &Done, index: u64, timeout: Duration) -> bool {
    let mut cur = done.index.lock().unwrap();
    if *cur >= index {
        return true;
    }
    let end = Instant::now() + timeout;
    while *cur < index {
        let Some(left) = end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) else { return false };
        cur = done.bell.wait_timeout(cur, left).unwrap().0;
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_wait(e: &Rusty, index: u64, timeout_ns: u64) -> u32 {
    let began = Instant::now();
    let ok = wait(&e.done, index, Duration::from_nanos(timeout_ns));
    if timeout_ns > 0 {
        e.done.wait_ns.fetch_add(began.elapsed().as_nanos() as i64, Ordering::Relaxed);
    }
    ok as u32
}

/// passes, merged passes, folded clears, blit encoders, draws, then nanoseconds: GPU, encoding, waiting for the GPU,
/// and last whether the frame went to the screen
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rusty_stats(e: &Rusty, out: *mut u64) {
    let s = *e.done.stats.lock().unwrap();
    let v = [s.passes, s.merged, s.folded_clears, s.blits, s.draws].map(u64::from);
    unsafe {
        std::ptr::copy_nonoverlapping(v.as_ptr(), out, 5);
        *out.add(5) = e.done.gpu_ns.load(Ordering::Relaxed) as u64;
        *out.add(6) = e.done.encode_ns.load(Ordering::Relaxed) as u64;
        *out.add(7) = e.done.wait_ns.load(Ordering::Relaxed) as u64;
        *out.add(8) = s.shown as u64;
    }
}
