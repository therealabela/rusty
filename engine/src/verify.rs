//! RUSTY_VERIFY=folder draws every fifth frame twice, with and without culling, and compares every pixel.
use crate::encoder::{op, size2, Clear, Frame, Take};
use crate::*;

pub struct Verify {
    folder: String,
    turn: u32,
    checked: u32,
    wrong: u32,
    worst: usize,
    saved: u32,
    /// Pixels that are clearly different: in all frames together, and in the worst one.
    clear: (usize, usize),
}

impl Verify {
    pub fn new() -> Option<Self> {
        let folder = std::env::var("RUSTY_VERIFY").ok()?;
        Some(Verify { folder, turn: 0, checked: 0, wrong: 0, worst: 0, saved: 0, clear: (0, 0) })
    }

    /// Returns false when it is not this frame's turn.
    pub fn frame(&mut self, e: &mut Engine, words: &[u64]) -> bool {
        self.turn += 1;
        let Some(shown) = present_source(words).filter(|_| self.turn % 5 == 0) else { return false };
        let t = unsafe { &*(shown as *const ProtocolObject<dyn MTLTexture>) };
        let (w, h) = (t.width(), t.height());
        let make = || e.dev.newBufferWithLength_options(w * h * 4, MTLResourceOptions::StorageModeShared).unwrap();
        let shots = [make(), make()];
        for (i, take) in [Take::First, Take::Second].into_iter().enumerate() {
            let (before, cb) = (e.queue.commandBuffer().unwrap(), e.queue.commandBuffer().unwrap());
            before.enqueue();
            // The second run must not know what the first one learned about clears.
            let (pending, clean): (Vec<(u64, Clear)>, Vec<(u64, Clear)>) = (e.pending.clone(), e.clean.clone());
            let cull = if i == 0 { e.cull.as_mut() } else { None };
            let mut f = Frame::new(&e.dev, &mut e.builtins, cull, before.clone(), cb.clone(), pending, clean);
            f.take = take;
            f.keep = Some((&e.done, e.submitted + 1));
            // The full run also keeps the original shaders, so this checks the ones built for a fog shape too.
            f.fog = (i == 0).then_some(&mut e.fog);
            // Present may let go of the picture, so the second run is copied just before it.
            f.copy_shown = Some(shots[i].clone());
            unsafe { f.run(words) };
            e.stats = f.stats;
            let after = (std::mem::take(&mut f.pending), std::mem::take(&mut f.clean));
            drop(f);
            if i == 1 {
                (e.pending, e.clean) = after;
            }
            before.commit();
            cb.commit();
            cb.waitUntilCompleted();
        }
        let [a, b] = shots.each_ref().map(|s| unsafe { std::slice::from_raw_parts(s.contents().as_ptr() as *const [u8; 4], w * h) });
        let off = a.iter().zip(b).filter(|(a, b)| a != b).count();
        // Enough to have a chance of being noticed.
        let clear = a.iter().zip(b).filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 8)).count();
        self.clear = (self.clear.0 + clear, self.clear.1.max(clear));
        self.checked += 1;
        if off > 0 {
            self.wrong += 1;
            self.worst = self.worst.max(off);
            // Keep the pictures of the worst ones.
            if clear > 0 && clear == self.clear.1 {
                self.saved = self.saved % 4 + 1;
                for (n, s) in [("culled", a), ("full", b)] {
                    let _ = std::fs::write(format!("{}/{}-{n}-{w}x{h}.rgba", self.folder, self.saved), s.as_flattened());
                }
            }
        }
        if self.checked % 50 == 0 || (off > 0 && self.wrong <= 20) {
            let score = e.cull.as_ref().map(|c| c.score);
            println!("[verify] {} frames checked, {} with differences, worst {} pixels, this one {off}, clearly visible: worst {}, {:.1} on average, faces {score:?}", self.checked, self.wrong, self.worst, self.clear.1, self.clear.0 as f64 / self.checked as f64);
        }
        true
    }
}

fn present_source(w: &[u64]) -> Option<u64> {
    let (mut i, mut found) = (0, None);
    while i < w.len() {
        if w[i] == op::PRESENT {
            found = Some(w[i + 2]);
        }
        i += 1 + capture::size(&w[i..]);
    }
    found
}

pub fn copy(cb: &ProtocolObject<dyn MTLCommandBuffer>, t: &ProtocolObject<dyn MTLTexture>, to: &ProtocolObject<dyn MTLBuffer>) {
    let (w, h) = (t.width(), t.height());
    let e = cb.blitCommandEncoder().unwrap();
    unsafe {
        e.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
            t, 0, 0, MTLOrigin { x: 0, y: 0, z: 0 }, size2(w as u64, h as u64), to, 0, w * 4, w * h * 4,
        );
    }
    e.endEncoding();
}
