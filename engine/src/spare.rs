//! Has the next big buffer ready before it is asked for.
//!
//! Sodium keeps all chunks in one buffer of up to 256 MB. When it is full, everything moves to a new one. The first time
//! the GPU uses that much memory, macOS has to find it and hand it over, and the whole game stands still for 50 to 100 ms.
//! That can be done ahead of time on another thread (see examples/wire.rs for the numbers). So once a big buffer is
//! nearly full, the next one is made ready, and after the move the old one waits to be the next. Until it is needed
//! again, macOS may use its memory for something else.
use crate::{Done, Obj};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

type Buf = ProtocolObject<dyn MTLBuffer>;
type Set = Obj<dyn MTLResidencySet>;

/// Smaller ones are handed over fast enough.
const BIG: usize = 32 << 20;
/// This long without new chunks, and the next buffer is not kept ready any more.
const QUIET: Duration = Duration::from_secs(10);

struct Spare {
    buffer: Obj<dyn MTLBuffer>,
    /// Keeps the memory in the GPU's hands. Only there from when it is made ready until it is a spare again.
    set: Option<Set>,
    /// The last frame that may use it.
    until: u64,
    offered: bool,
}
// Metal's objects may be used from any thread.
unsafe impl Send for Spare {}

#[derive(Default)]
struct Big {
    set: Option<Set>,
    /// The next one is being made ready.
    full: bool,
    /// The last finished frame when the game got it.
    born: u64,
    /// What the game asked for. The buffer can be bigger.
    asked: usize,
}
unsafe impl Send for Big {}

struct Tools(Obj<dyn MTLDevice>, Obj<dyn MTLCommandQueue>);
unsafe impl Send for Tools {}

#[derive(Default)]
pub struct Spares {
    tools: Option<Tools>,
    /// The big buffers the game has now.
    big: HashMap<u64, Big>,
    kept: Vec<Spare>,
    /// When chunks were last written.
    busy: Option<Instant>,
}

pub fn is_big(len: usize) -> bool {
    len >= BIG
}

/// A bigger buffer does the job too, as long as it is not a waste.
fn fits(have: usize, asked: usize) -> bool {
    have >= asked && have <= asked + asked / 2
}

impl Spares {
    pub fn set_up(&mut self, dev: &Obj<dyn MTLDevice>, queue: &Obj<dyn MTLCommandQueue>) {
        self.tools = Some(Tools(dev.clone(), queue.clone()));
    }

    fn pick(&mut self, len: usize, finished: u64) -> Option<Spare> {
        let i = self.kept.iter().position(|s| fits(s.buffer.length(), len) && s.until <= finished)?;
        let s = self.kept.swap_remove(i);
        if s.offered {
            s.buffer.setPurgeableState(MTLPurgeableState::NonVolatile);
        }
        Some(s)
    }

    /// For the game: a buffer of at least this size that the GPU is done with, and whether it is ready to go.
    pub fn take(&mut self, len: usize, finished: u64) -> Option<(u64, bool)> {
        let s = self.pick(len, finished)?;
        let (ready, handle) = (s.set.is_some(), Retained::into_raw(s.buffer) as *mut () as u64);
        self.big.insert(handle, Big { set: s.set, full: false, born: finished, asked: len });
        Some((handle, ready))
    }

    pub fn made(&mut self, handle: u64, asked: usize, finished: u64) {
        self.big.insert(handle, Big { born: finished, asked, ..Default::default() });
    }

    /// The game lets go of something. True if it was a big buffer, which is now kept here.
    pub fn keep(&mut self, handle: u64, frame: u64) -> bool {
        let Some(big) = self.big.remove(&handle) else { return false };
        if let Some(buffer) = unsafe { Retained::from_raw(handle as *mut Buf) } {
            self.add(Spare { buffer, set: big.set, until: frame, offered: false });
        }
        true
    }

    fn add(&mut self, new: Spare) {
        let len = new.buffer.length();
        // Never trade one that is ready for one that is not known to be.
        let alike = |s: &Spare| fits(s.buffer.length(), len) || fits(len, s.buffer.length());
        if self.kept.iter().any(|s| alike(s) && s.set.is_some() && s.until == 0) {
            return self.let_go(&new.set);
        }
        // One of about each size will do, and two in all. Chunks move to bigger buffers, so the smallest goes first. The
        // game can let go of small ones long after it moved on, and those must not push out the one it needs next.
        while let Some(i) = self.kept.iter().position(alike) {
            let old = self.kept.remove(i);
            self.let_go(&old.set);
        }
        self.kept.push(new);
        if self.kept.len() > 2 {
            let i = (0..self.kept.len()).min_by_key(|i| self.kept[*i].buffer.length()).unwrap();
            let old = self.kept.remove(i);
            self.let_go(&old.set);
        }
    }

    fn let_go(&self, set: &Option<Set>) {
        if let (Some(set), Some(Tools(_, queue))) = (set, &self.tools) {
            queue.removeResidencySet(set);
            set.endResidency();
        }
    }

    /// Spares the GPU is done with, and that nobody will ask for soon, are macOS's to use.
    pub fn offer(&mut self, finished: u64) {
        if self.kept.iter().all(|s| s.offered) {
            return;
        }
        // Standing still, nothing is loaded, and nothing will have to move.
        if self.busy.is_some_and(|t| t.elapsed() > QUIET) {
            self.busy = None;
            self.big.values_mut().for_each(|b| b.full = false);
        }
        let soon: Vec<usize> = self.big.values().filter(|b| b.full).map(|b| b.asked).collect();
        for i in 0..self.kept.len() {
            let s = &self.kept[i];
            if !s.offered && s.until <= finished && !soon.iter().any(|asked| fits(s.buffer.length(), *asked)) {
                let set = self.kept[i].set.take();
                self.let_go(&set);
                self.kept[i].buffer.setPurgeableState(MTLPurgeableState::Volatile);
                self.kept[i].offered = true;
                if crate::watch() {
                    eprintln!("[watch] {} MB is macOS's to use", self.kept[i].buffer.length() >> 20);
                }
            }
        }
    }
}

/// Something was written to a buffer, up to `end`.
pub fn wrote(done: &Arc<Done>, handle: u64, end: u64) {
    let len = unsafe { &*(handle as *const Buf) }.length();
    if !is_big(len) || !objc2::available!(macos = 15.0) {
        return;
    }
    let finished = *done.index.lock().unwrap();
    let mut all = done.spares.lock().unwrap();
    let Some(big) = all.big.get_mut(&handle) else { return };
    if big.full {
        // Any new chunk means the game is still loading, wherever in the buffer it went.
        all.busy = Some(Instant::now());
        return;
    }
    // Right after a move the buffer before it is still in use, and is about to become the spare.
    if (end as usize) < big.asked / 5 * 4 || finished < big.born + 30 {
        return;
    }
    big.full = true;
    // Sometimes the next one is a little bigger.
    let len = (big.asked + big.asked / 8).next_multiple_of(1 << 20);
    all.busy = Some(Instant::now());
    let old = all.pick(len, finished);
    let Some(Tools(dev, queue)) = &all.tools else { return };
    let (tools, done) = (Tools(dev.clone(), queue.clone()), done.clone());
    let work = move || {
        let (tools, old) = (tools, old);
        let Tools(dev, queue) = &tools;
        let began = Instant::now();
        let ready = || -> Option<Spare> {
            let buffer = match old {
                Some(s) => s.buffer,
                None => dev.newBufferWithLength_options(len, MTLResourceOptions::StorageModeShared)?,
            };
            let set = dev.newResidencySetWithDescriptor_error(&MTLResidencySetDescriptor::new()).ok()?;
            set.addAllocation(ProtocolObject::from_ref(&*buffer));
            set.commit();
            set.requestResidency();
            queue.addResidencySet(&set);
            Some(Spare { buffer, set: Some(set), until: 0, offered: false })
        };
        if let Some(s) = objc2::rc::autoreleasepool(|_| ready()) {
            done.spares.lock().unwrap().add(s);
            if crate::watch() {
                eprintln!("[watch] {} MB nearly full, the next one was ready after {:.1} ms", len >> 20, began.elapsed().as_secs_f64() * 1e3);
            }
        }
    };
    drop(std::thread::Builder::new().name("Rusty next buffer".into()).spawn(work));
}

#[cfg(test)]
mod tests {
    use super::*;

    const KB: usize = 1 << 10;

    fn buffer(dev: &ProtocolObject<dyn MTLDevice>, len: usize) -> Obj<dyn MTLBuffer> {
        dev.newBufferWithLength_options(len, MTLResourceOptions::StorageModeShared).unwrap()
    }

    /// As it went in the game, with KB for MB: the old buffers come back after the next one was made ready.
    #[test]
    fn old_small_buffers_do_not_push_out_the_ready_one() {
        let Some(dev) = MTLCreateSystemDefaultDevice() else { return };
        let ready = |len| {
            let set = dev.newResidencySetWithDescriptor_error(&MTLResidencySetDescriptor::new()).unwrap();
            Spare { buffer: buffer(&dev, len), set: Some(set), until: 0, offered: false }
        };
        let old = |len| Spare { buffer: buffer(&dev, len), set: None, until: 7, offered: false };
        let mut s = Spares::default();
        s.add(ready(36 * KB));
        s.add(ready(144 * KB));
        s.add(ready(288 * KB));
        assert_eq!(s.kept.len(), 2);
        let (first, was_ready) = s.take(256 * KB, 9).unwrap();
        assert!(was_ready);
        s.add(ready(288 * KB));
        for len in [32, 128, 256] {
            s.add(old(len * KB));
        }
        let (second, was_ready) = s.take(273 * KB, 9).unwrap();
        assert!(was_ready && second != first);
        // Nothing the GPU still uses is handed out.
        s.add(old(300 * KB));
        assert!(s.take(300 * KB, 6).is_none());
        assert!(s.take(300 * KB, 7).is_some());
        for h in [first, second] {
            assert!(s.keep(h, 10));
        }
    }
}
