//! Sodium Extra lets the player pick a fog shape, and its shader works out which one it is for every single pixel.
//! The answer is the same for the whole frame, so Rusty reads the setting once and uses a shader built for it.
use crate::encoder::op;
use crate::pipeline::Pipeline;
use objc2::runtime::ProtocolObject;
use objc2_metal::MTLBuffer;

/// Shapes are marked by adding this many blocks, times the shape, to the fog distances.
pub const BAND: f32 = 1048576.0;
/// Copies from this many submits back may still be on their way.
const IN_FLIGHT: usize = 8;

type Range = (u64, u64, u64);

#[derive(Default)]
pub struct Fog {
    recent: [Vec<Range>; IN_FLIGHT],
    turn: usize,
    /// Always use the shader as it came.
    pub off: bool,
    /// Build shaders on the spot instead of in the background, so tests always measure the finished thing.
    pub wait: bool,
}

fn touches(a: Range, b: Range) -> bool {
    a.0 == b.0 && a.1 < b.1 + b.2 && b.1 < a.1 + a.2
}

/// The same test the shader does.
fn shape_of(start: f32, end: f32) -> u32 {
    let inside = |v: f32, s: f32| v >= s * BAND && v < s * BAND + BAND;
    (1..=3).rev().find(|s| inside(start, *s as f32) && inside(end, *s as f32)).unwrap_or(0)
}

impl Fog {
    pub fn new() -> Fog {
        Fog { off: std::env::var_os("RUSTY_NO_FOG").is_some(), ..Default::default() }
    }

    /// The fog shape this frame's terrain uses, or None unless it is certain.
    ///
    /// # Safety
    /// Every pointer in the words must be a live object handed out by this library.
    pub unsafe fn shape(&mut self, w: &[u64]) -> Option<u32> {
        self.turn = (self.turn + 1) % IN_FLIGHT;
        let mut copies: Vec<(Range, u64, u64)> = vec![];
        let mut slots = [(0u64, 0u64); 32];
        let mut fog: Option<(usize, usize)> = None;
        // Where the setting sits, and how many copies came before its first use.
        let mut place: Option<(Range, usize)> = None;
        let mut sure = !self.off;
        let mut i = 0;
        while i < w.len() {
            let a = &w[i + 1..];
            match w[i] {
                op::BEGIN_PASS => (slots, fog) = ([(0, 0); 32], None),
                op::PIPELINE => fog = unsafe { &*(a[0] as *const Pipeline) }.fog_place(),
                op::BUFFER if a[0] & 1 << 9 != 0 => slots[a[0] as usize & 31] = (a[1], a[2]),
                op::COPY_BB | op::COPY_EARLY => copies.push(((a[2], a[3], a[4]), a[0], a[1])),
                op::DRAW | op::DRAW_INDEXED | op::MULTI_INDEXED | op::MULTI | op::INDIRECT | op::INDEXED_INDIRECT => {
                    if let Some((slot, at)) = fog {
                        let here = (slots[slot].0, slots[slot].1 + at as u64, 8);
                        match place {
                            None => place = Some((here, copies.len())),
                            Some((p, _)) => sure &= p == here,
                        }
                    }
                }
                _ => {}
            }
            i += 1 + crate::capture::size(&w[i..]);
        }
        let read = |b: u64, at: u64| {
            let b = unsafe { &*(b as *const ProtocolObject<dyn MTLBuffer>) };
            (at as usize + 8 <= b.length()).then(|| unsafe { ((b.contents().as_ptr() as *const u8).add(at as usize) as *const [f32; 2]).read_unaligned() })
        };
        let old = |r: Range| self.recent.iter().flatten().any(|c| touches(*c, r));
        let found = place.filter(|(p, _)| sure && p.0 != 0).and_then(|(p, before)| {
            if copies[before..].iter().any(|c| touches(c.0, p)) {
                return None;
            }
            match copies[..before].iter().rev().find(|c| touches(c.0, p)) {
                // Uploaded this frame: look at what is being uploaded, as long as that is not itself the result of a copy.
                Some(&(to, from, at)) => {
                    let source = (from, at + (p.1.max(to.1) - to.1), 8);
                    let whole = to.1 <= p.1 && p.1 + 8 <= to.1 + to.2;
                    (whole && !old(source) && !copies.iter().any(|c| touches(c.0, source))).then(|| read(source.0, source.1)).flatten()
                }
                None if old(p) => None,
                None => read(p.0, p.1),
            }
        });
        let turn = &mut self.recent[self.turn];
        turn.clear();
        turn.extend(copies.iter().map(|c| c.0));
        found.map(|[start, end]| shape_of(start, end))
    }
}

/// How far into u_Globals the distances are that the shape is hidden in.
pub fn place(fs: &str) -> Option<usize> {
    // Only when the shader is letter for letter the one this was written for.
    const GLOBALS: &str = "struct u_Globals\n{\n    float4x4 u_ProjectionMatrix;\n    float4x4 u_ModelViewMatrix;\n    float4 u_FogColor;\n    float2 u_EnvironmentFog;\n    float2 u_RenderFog;\n";
    (fs.contains(GLOBALS) && fs.contains(TEST) && fs.contains(".u_RenderFog;") && [1, 2, 3].iter().all(|s| fs.contains(&format!("= {}.0;", s * BAND as u32)))).then_some(64 + 64 + 16 + 8)
}

const TEST: &str = "bool sodium_extra_is_shape_encoded(thread const float& renderDistanceStart, thread const float& renderDistanceEnd, thread const float& offset)
{
    float bandEnd = offset + 1048576.0;
    return (((renderDistanceStart >= offset) && (renderDistanceStart < bandEnd)) && (renderDistanceEnd >= offset)) && (renderDistanceEnd < bandEnd);
}";

/// The same shader with the question already answered.
pub fn build_for(fs: &str, shape: u32) -> String {
    let head = TEST.split('{').next().unwrap();
    fs.replace(TEST, &format!("{head}{{\n    return offset == {}.0;\n}}", shape * BAND as u32))
}

#[test]
fn shapes() {
    assert_eq!(shape_of(200.0, 288.0), 0);
    assert_eq!(shape_of(BAND + 200.0, BAND + 288.0), 1);
    assert_eq!(shape_of(2.0 * BAND, 2.0 * BAND + 1.0), 2);
    assert_eq!(shape_of(3.0 * BAND + 5.0, 3.0 * BAND + 6.0), 3);
    // Mixed or broken values are the normal shape in the shader too.
    assert_eq!(shape_of(BAND + 1.0, 2.0 * BAND + 1.0), 0);
    assert_eq!(shape_of(f32::NAN, 3.0 * BAND), 0);
    assert_eq!(shape_of(4.0 * BAND, 4.0 * BAND), 0);
}
