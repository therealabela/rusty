//! RUSTY_PROFILE=1 prints how long the GPU spends on each pass. Off costs nothing.
use crate::{Dev, Obj};
use objc2_foundation::NSRange;
use objc2_metal::*;
use std::sync::Mutex;

const MAX: usize = 32;

pub struct Recorder {
    samples: Obj<dyn MTLCounterSampleBuffer>,
    names: Vec<(String, u32)>,
    /// Triangles, drawn by each pass so far.
    pub tris: Vec<u64>,
    /// RUSTY_PROFILE=probe: did each draw of the first pass put anything on screen?
    pub seen: Option<Obj<dyn MTLBuffer>>,
    pub seen_tris: Vec<u64>,
    pub probing: bool,
    pub detail: bool,

}

#[derive(Default)]
struct Totals {
    frames: u32,
    rows: Vec<(String, [f64; 3], u32)>,
    encode: f64,
}
static TOTALS: Mutex<Option<Totals>> = Mutex::new(None);

impl Recorder {
    pub fn new(dev: &Dev) -> Option<Self> {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var_os("RUSTY_PROFILE").is_some()) {
            return None;
        }
        let seen = std::env::var("RUSTY_PROFILE").is_ok_and(|v| v == "probe").then(|| dev.newBufferWithLength_options(65536, MTLResourceOptions::StorageModeShared)).flatten();
        let set = dev.counterSets()?.iter().find(|s| s.name().to_string() == "timestamp")?;
        let d = MTLCounterSampleBufferDescriptor::new();
        d.setCounterSet(Some(&set));
        d.setStorageMode(MTLStorageMode::Shared);
        unsafe { d.setSampleCount(MAX * 4) };
        Some(Recorder { samples: dev.newCounterSampleBufferWithDescriptor_error(&d).ok()?, names: vec![], tris: vec![], seen, seen_tris: vec![], probing: false, detail: std::env::var("RUSTY_PROFILE").is_ok_and(|v| v == "detail") })
    }

    pub fn pass(&mut self, d: &MTLRenderPassDescriptor, name: String, draws: u32) {
        let i = self.names.len();
        if i >= MAX {
            return;
        }
        unsafe {
            let a = d.sampleBufferAttachments().objectAtIndexedSubscript(0);
            a.setSampleBuffer(Some(&self.samples));
            a.setStartOfVertexSampleIndex(i * 4);
            a.setEndOfVertexSampleIndex(i * 4 + 1);
            a.setStartOfFragmentSampleIndex(i * 4 + 2);
            a.setEndOfFragmentSampleIndex(i * 4 + 3);
        }
        self.probing = name.ends_with("d1") && self.seen_tris.is_empty();
        if self.probing {
            d.setVisibilityResultBuffer(self.seen.as_deref());
        }
        self.names.push((name, draws));
        self.tris.push(0);
    }

    /// Times a compute encoder. It has one stage, shown as "vertex".
    pub fn compute(&mut self, d: &MTLComputePassDescriptor, name: &str, draws: u32) {
        let i = self.names.len();
        if i >= MAX {
            return;
        }
        unsafe {
            let a = d.sampleBufferAttachments().objectAtIndexedSubscript(0);
            a.setSampleBuffer(Some(&self.samples));
            a.setStartOfEncoderSampleIndex(i * 4);
            a.setEndOfEncoderSampleIndex(i * 4 + 1);
        }
        self.names.push((name.into(), draws));
        self.tris.push(0);
    }

    pub fn finish(self, encode_ns: f64) {
        let n = self.names.len();
        if let Some(b) = &self.seen {
            let r = unsafe { std::slice::from_raw_parts(b.contents().as_ptr() as *const u64, self.seen_tris.len()) };
            let (all, hidden): (u64, u64) = self.seen_tris.iter().zip(r).fold((0, 0), |a, (t, r)| (a.0 + t, a.1 + if *r == 0 { *t } else { 0 }));
            let k = r.iter().filter(|r| **r == 0).count();
            println!("[probe] {} draws, {k} show nothing. {all} triangles, {hidden} of them wasted", r.len());
        }
        let Some(data) = (unsafe { self.samples.resolveCounterRange(NSRange::new(0, n * 4)) }) else { return };
        let bytes = data.to_vec();
        let t: Vec<u64> = bytes.chunks_exact(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
        let mut g = TOTALS.lock().unwrap();
        let g = g.get_or_insert_default();
        for i in 0..n {
            let v = &t[i * 4..i * 4 + 4];
            let next = self.names.get(i + 1).map_or(self.names[i].1, |x| x.1);
            let nth = self.names[..i].iter().filter(|x| x.0 == self.names[i].0).count();
            let name = format!("{} #{nth}", self.names[i].0);
            let at = g.rows.iter().position(|r| r.0 == name).unwrap_or_else(|| {
                g.rows.push((name, [0.0; 3], 0));
                g.rows.len() - 1
            });
            g.rows[at].1[0] += v[1].saturating_sub(v[0]) as f64;
            if !self.names[i].0.starts_with("cull") {
                g.rows[at].1[1] += v[3].saturating_sub(v[2]) as f64;
            }
            g.rows[at].1[2] += self.tris[i] as f64;
            g.rows[at].2 += next - self.names[i].1;
        }
        g.frames += 1;
        g.encode += encode_ns;
        if g.frames == 1000 {
            println!("[profile] average of 1000 frames, encode {:.3} ms", g.encode / 1e9);
            for (name, [v, f, t], draws) in &g.rows {
                println!("[profile]   {name:<22} draws {:>5}  triangles {:>8.0}  vertex {:.3} ms  fragment {:.3} ms", draws / 1000, t / 1000.0, v / 1e9, f / 1e9);
            }
            *g = Totals::default();
        }
    }
}
