//! Turning a frame's words into Metal commands takes a moment, and the game does not need to stand still for it.
use crate::*;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::MutexGuard;
use std::thread::JoinHandle;

/// What Java holds on to. The engine itself is worked by a thread of its own, or by the caller if that is switched off.
pub struct Rusty {
    pub dev: Obj<dyn MTLDevice>,
    pub(crate) done: Arc<Done>,
    engine: Arc<Mutex<Engine>>,
    line: Arc<Line>,
    worker: Option<JoinHandle<()>>,
    sent: AtomicU64,
    threaded: AtomicBool,
    /// How long the game has been waiting for the GPU per frame lately, in nanoseconds.
    waits: AtomicI64,
}

/// A game that waits this long for the GPU gains nothing from the thread, and waking it up only makes the GPU start later.
const IDLE_NS: i64 = 40_000;

/// The frames waiting for the thread, oldest first.
#[derive(Default)]
struct Line {
    state: Mutex<Waiting>,
    bell: Condvar,
}
#[derive(Default)]
struct Waiting {
    frames: std::collections::VecDeque<(usize, usize)>,
    working: bool,
    closed: bool,
}

/// Metal objects may be used from any thread, the bindings just do not say so.
struct AnyThread(Arc<Mutex<Engine>>);
unsafe impl Send for AnyThread {}

fn work(engine: AnyThread, line: &Line) {
    surface::hurry();
    let engine = engine.0;
    loop {
        let (words, n) = {
            let mut s = line.state.lock().unwrap();
            s.working = false;
            line.bell.notify_all();
            let mut s = line.bell.wait_while(s, |s| s.frames.is_empty() && !s.closed).unwrap();
            let Some(next) = s.frames.pop_front() else { return };
            s.working = true;
            next
        };
        submit(&mut engine.lock().unwrap(), unsafe { std::slice::from_raw_parts(words as *const u64, n) });
    }
}

impl Rusty {
    pub fn new(e: Engine) -> Rusty {
        let (dev, done, line) = (e.dev.clone(), e.done.clone(), Arc::new(Line::default()));
        #[allow(clippy::arc_with_non_send_sync)]
        let engine = Arc::new(Mutex::new(e));
        let (theirs, l) = (AnyThread(engine.clone()), line.clone());
        let worker = std::thread::Builder::new().name("Rusty".into()).spawn(move || work(theirs, &l)).expect("engine thread");
        Rusty { dev, done, engine, line, worker: Some(worker), sent: AtomicU64::new(0), threaded: AtomicBool::new(true), waits: AtomicI64::new(0) }
    }

    /// Hands over the next frame and returns its number.
    /// # Safety
    /// The words have to stay as they are until the frame is finished.
    pub unsafe fn send(&self, words: *const u64, n: usize) -> u64 {
        let index = self.sent.fetch_add(1, Ordering::Relaxed) + 1;
        let waited = self.done.wait_ns.swap(0, Ordering::Relaxed);
        let waits = (self.waits.load(Ordering::Relaxed) * 7 + waited) / 8;
        self.waits.store(waits, Ordering::Relaxed);
        if self.threaded.load(Ordering::Relaxed) && waits < IDLE_NS {
            self.line.state.lock().unwrap().frames.push_back((words as usize, n));
            self.line.bell.notify_all();
        } else {
            submit(&mut self.engine(), unsafe { std::slice::from_raw_parts(words, n) });
        }
        index
    }

    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    /// Waits until every frame handed over so far is with the GPU.
    pub fn idle(&self) {
        let s = self.line.state.lock().unwrap();
        drop(self.line.bell.wait_while(s, |s| s.working || !s.frames.is_empty()).unwrap());
    }

    /// The engine itself, between two frames.
    pub fn engine(&self) -> MutexGuard<'_, Engine> {
        self.idle();
        self.engine.lock().unwrap()
    }

    pub fn own_thread(&self, on: bool) {
        self.idle();
        self.threaded.store(on, Ordering::Relaxed);
    }
}

impl Drop for Rusty {
    fn drop(&mut self) {
        self.line.state.lock().unwrap().closed = true;
        self.line.bell.notify_all();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
