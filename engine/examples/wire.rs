//! wire: what makes the first use of a 256 MB buffer slow, and what helps.
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::*;
use std::time::{Duration, Instant};
type Buf = Retained<ProtocolObject<dyn MTLBuffer>>;
const N: usize = 256 << 20;

fn main() {
    let dev = MTLCreateSystemDefaultDevice().unwrap();
    let q = dev.newCommandQueue().unwrap();
    let make = |n| -> Buf { dev.newBufferWithLength_options(n, MTLResourceOptions::StorageModeShared).unwrap() };
    let src = make(1 << 20);
    let use_it = |what: &str, b: &Buf| {
        let began = Instant::now();
        let cb = q.commandBuffer().unwrap();
        let e = cb.blitCommandEncoder().unwrap();
        unsafe { e.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(&src, 0, b, 0, 1 << 20) };
        e.endEncoding();
        cb.commit();
        cb.waitUntilCompleted();
        println!("{what:58} {:6.1} ms", began.elapsed().as_secs_f64() * 1e3);
    };
    use_it("warm up", &src);
    for _ in 0..2 {
        let b = make(N);
        use_it("fresh", &b);
        use_it("  right after", &b);
        std::thread::sleep(Duration::from_secs(4));
        use_it("  after 4 s without use", &b);
        b.setPurgeableState(MTLPurgeableState::Volatile);
        std::thread::sleep(Duration::from_secs(4));
        let s = b.setPurgeableState(MTLPurgeableState::NonVolatile);
        use_it(&format!("  after 4 s on offer (state was {})", s.0), &b);
        drop(b);
        let b = make(N);
        unsafe { std::ptr::write_bytes(b.contents().as_ptr() as *mut u8, 0, N) };
        use_it("written by the CPU first", &b);
        drop(b);
        let b = make(N);
        let d = MTLResidencySetDescriptor::new();
        let set = dev.newResidencySetWithDescriptor_error(&d).unwrap();
        set.addAllocation(ProtocolObject::from_ref(&*b));
        set.commit();
        let began = Instant::now();
        set.requestResidency();
        println!("{:58} {:6.1} ms", "  asking for residency", began.elapsed().as_secs_f64() * 1e3);
        std::thread::sleep(Duration::from_millis(300));
        use_it("residency asked for 0.3 s before", &b);
        std::thread::sleep(Duration::from_secs(4));
        use_it("  after 4 s without use", &b);
        set.endResidency();
    }
}
