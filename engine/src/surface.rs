//! The Metal layer that sits in Minecraft's window.
use crate::{Dev, Obj};
use dispatch2::run_on_main;
use objc2::rc::{autoreleasepool, Retained};
use objc2_app_kit::{NSScreen, NSWindow};
use objc2_core_foundation::CGSize;
use objc2_core_graphics::{kCGColorSpaceSRGB, CGColorSpace};
use objc2_metal::*;
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

type Drawable = Obj<dyn CAMetalDrawable>;

/// Off: every frame waits its turn for the screen, like with vsync.
pub static NEVER_WAIT: AtomicBool = AtomicBool::new(true);

/// macOS only has three screen buffers to hand out, and asking for one blocks until the screen lets go of it.
/// So a thread of its own does the asking, and a frame that finds none ready is simply not shown: with vsync off
/// the screen could not have shown it anyway, and the next frame, a moment later, is newer.
pub struct Surface {
    layer: Retained<CAMetalLayer>,
    shared: Arc<Shared>,
    vsync: bool,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    bell: Condvar,
}

#[derive(Default)]
struct Slot {
    ready: Option<MainOnly<Drawable>>,
    size: (u32, u32),
    closed: bool,
}

/// Layers and drawables may move between threads, the bindings just do not say so.
struct MainOnly<T>(T);
unsafe impl<T> Send for MainOnly<T> {}

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
}
const USER_INTERACTIVE: u32 = 0x21;

/// Tells macOS that someone is waiting for this thread's work.
pub fn hurry() {
    unsafe { pthread_set_qos_class_self_np(USER_INTERACTIVE, 0) };
}

fn fits(d: &Drawable, size: (u32, u32)) -> bool {
    let t = d.texture();
    (t.width(), t.height()) == (size.0 as usize, size.1 as usize)
}

fn fetch(layer: MainOnly<Retained<CAMetalLayer>>, shared: &Shared) {
    hurry();
    loop {
        {
            let s = shared.slot.lock().unwrap();
            let s = shared.bell.wait_while(s, |s| !s.closed && (s.ready.is_some() || s.size.0 == 0 || s.size.1 == 0)).unwrap();
            if s.closed {
                return;
            }
        }
        let got = autoreleasepool(|_| layer.0.nextDrawable().map(MainOnly));
        let Some(d) = got else {
            // Happens while the window is hidden.
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        let mut s = shared.slot.lock().unwrap();
        // The window may have changed size in the meantime.
        if !s.closed && fits(&d.0, s.size) {
            s.ready = Some(d);
            shared.bell.notify_all();
        }
    }
}

impl Surface {
    /// # Safety
    /// `window` must be the live NSWindow that GLFW made.
    pub unsafe fn new(dev: &Dev, window: u64) -> Option<Surface> {
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(dev));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(true);
        layer.setOpaque(true);
        layer.setMaximumDrawableCount(3);
        layer.setColorspace(CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).as_deref());
        let l = MainOnly(layer.clone());
        // Ixeris can put rendering on its own thread, but AppKit only answers to the main one.
        run_on_main(move |main| {
            let l = l;
            let w = unsafe { &*(window as *const NSWindow) };
            let Some(view) = w.contentView() else { return false };
            l.0.setContentsScale(w.backingScaleFactor());
            // Vulkan's picture reaches the screen with its colors untouched. Naming the screen's own color space does the
            // same. With sRGB, macOS adjusts them to the screen, and the game looks a little darker than on Vulkan.
            if let Some(own) = w.screen().or_else(|| NSScreen::mainScreen(main)).and_then(|s| s.colorSpace()).and_then(|c| c.CGColorSpace()) {
                l.0.setColorspace(Some(&own));
            }
            view.setLayer(Some(&l.0));
            view.setWantsLayer(true);
            true
        })
        .then(|| {
            let shared = Arc::new(Shared::default());
            let (l, s) = (MainOnly(layer.clone()), shared.clone());
            std::thread::Builder::new().name("Rusty screen".into()).spawn(move || fetch(l, &s)).expect("screen thread");
            Surface { layer, shared, vsync: false }
        })
    }

    pub fn configure(&mut self, w: u32, h: u32, vsync: bool) {
        let mut s = self.shared.slot.lock().unwrap();
        (s.ready, s.size, self.vsync) = (None, (w, h), vsync);
        self.layer.setDrawableSize(CGSize { width: w as f64, height: h as f64 });
        self.layer.setDisplaySyncEnabled(vsync);
        self.shared.bell.notify_all();
    }

    /// A screen buffer, if one is free. With vsync on this waits for one, which is what keeps the pace.
    pub fn next(&mut self) -> Option<Drawable> {
        let mut s = self.shared.slot.lock().unwrap();
        if self.vsync || !NEVER_WAIT.load(Ordering::Relaxed) {
            s = self.shared.bell.wait_timeout_while(s, Duration::from_secs(1), |s| s.ready.is_none()).unwrap().0;
        }
        let d = s.ready.take();
        self.shared.bell.notify_all();
        d.map(|d| d.0)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        let mut s = self.shared.slot.lock().unwrap();
        (s.closed, s.ready) = (true, None);
        self.shared.bell.notify_all();
    }
}
