//! Finds out how far a shader pack moves blocks, by asking its own shader.
//!
//! The culler tests boxes around where blocks are stored. Packs make leaves and grass sway, and nothing stops one from
//! bending the whole world. So a few chunks at a time are sent through a copy of the pack's vertex shader that draws
//! nothing and only notes how far each corner ended up from where it is stored.
use crate::cull::Batch;
use crate::pipeline::{compile, PUSH_SLOT, VERTEX_SLOT_TOP};
use crate::{Dev, Obj};
use objc2::runtime::ProtocolObject;
use objc2_metal::*;
use std::cell::Cell;
use std::ptr::NonNull;

const FOUND_SLOT: usize = 24;
const SCREEN_SLOT: usize = 23;
/// Farther than this and a block that is not supposed to move did.
const STILL: f32 = 0.02;
/// Nothing sways this far. It has to be a pack that does something else.
const WILD: f32 = 4.0;

pub struct Probe {
    pso: Obj<dyn MTLRenderPipelineState>,
    /// The farthest a block without and with a number of its own moved, in thousandths of a block.
    found: Obj<dyn MTLBuffer>,
    globals_slot: usize,
    pub sent: Cell<u32>,
}

/// What the measuring says about a shader.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verdict {
    /// Not enough chunks measured yet.
    Unsure,
    /// Swaying blocks move this far at most, so far. The others stay put.
    Sways(f32),
    Strange(f32, f32),
}

impl Probe {
    /// None if the shader needs more than the pack's settings and the region to place a block.
    pub fn new(dev: &Dev, vs: &str, vd: &MTLVertexDescriptor, globals_slot: usize) -> Option<Probe> {
        let at = vs.rfind("\nvertex main0_out main0(main0_in in [[stage_in]]")? + 1;
        let head = &vs[at..at + vs[at..].find(")\n{")?];
        if head.contains("[[texture(") || head.matches("[[buffer(").count() != 2 || head.contains("_id]]") {
            return None;
        }
        let name = |kind: &str| Some(head.split(kind).nth(1)?.split(' ').next()?.to_string());
        let (g, r) = (name("constant OfGlobals& ")?, name("constant OfSodiumRegion& ")?);
        let (body, _) = vs[at + head.len()..].rsplit_once("    return out;\n}")?;
        let id = if vs.contains(" a_BlockId [[attribute(") { "in.a_BlockId >> 1 != 0" } else { "false" };
        let src = format!(
            "{}{}, device atomic_uint *rusty_found [[buffer({FOUND_SLOT})]], constant float2 &rusty_screen [[buffer({SCREEN_SLOT})]]{body}
    uint3 rs = uint3(0, 10, 20);
    uint rid = uint(in.a_LightAndData.w);
    float3 rp = float3((((uint3(in.a_Position.x) >> rs) & 1023) << 10) | ((uint3(in.a_Position.y) >> rs) & 1023)) * (32.0 / 1048576.0) - 8.0;
    rp += float3((rid >> 5) & 7, rid & 3, (rid >> 2) & 7) * 16.0 + float3({r}.of_RegionOffset);
    float4x4 rm = {g}.of_ModelViewProjectionMatrix;
    float4 rw = rm * float4(rp, 1.0);
    rw.z = {g}.of_DepthConv.x * rw.z + {g}.of_DepthConv.y * rw.w;
    float4 rd = out.gl_Position - float4(rw.x, -rw.y, rw.z, rw.w);
    // Packs hide a face by putting it nowhere. That is fine.
    bool rusty_gone = any((as_type<uint4>(out.gl_Position) & 0x7f800000) == 0x7f800000);
    // The same spot give or take a pixel, which is what smoothing over frames does.
    bool rusty_same = all(abs(rd.xy) * rusty_screen <= 2.0 * abs(rw.w)) && abs(rd.w) <= abs(rw.w) * 1e-4 && abs(rd.z) <= 1e-4;
    if (!rusty_gone && !rusty_same) {{
        // Which way in the world gives this change on screen.
        float3 a = float3(rm[0].x, rm[1].x, rm[2].x), b = float3(rm[0].y, rm[1].y, rm[2].y), c = float3(rm[0].w, rm[1].w, rm[2].w);
        float3 way = (cross(b, c) * rd.x - cross(c, a) * rd.y + cross(a, b) * rd.w) / dot(a, cross(b, c));
        float rusty_far = max(abs(way.x), max(abs(way.y), abs(way.z)));
        atomic_fetch_max_explicit(&rusty_found[{id} ? 1 : 0], uint(min(rusty_far, 1000.0) * 1000.0), memory_order_relaxed);
    }}
}}\n",
            &vs[..at],
            head.replacen("vertex main0_out", "vertex void", 1),
        );
        let build = || -> Result<_, String> {
            let d = MTLRenderPipelineDescriptor::new();
            let f = compile(dev, &src, "measuring")?;
            d.setVertexFunction(Some(&f));
            d.setVertexDescriptor(Some(vd));
            d.setRasterizationEnabled(false);
            dev.newRenderPipelineStateWithDescriptor_error(&d).map_err(|e| e.localizedDescription().to_string())
        };
        let pso = build().map_err(|e| eprintln!("[Rusty] cannot measure this pack, so its hidden blocks are drawn: {e}")).ok()?;
        let found = dev.newBufferWithLength_options(8, MTLResourceOptions::StorageModeShared)?;
        unsafe { *(found.contents().as_ptr() as *mut [u32; 2]) = [0; 2] };
        Some(Probe { pso, found, globals_slot, sent: Cell::new(0) })
    }

    pub fn verdict(&self, enough: u32) -> Verdict {
        let [still, sway] = unsafe { std::ptr::read_volatile(self.found.contents().as_ptr() as *const [u32; 2]) }.map(|v| v as f32 / 1000.0);
        if still > STILL || sway > WILD {
            Verdict::Strange(still, sway)
        } else if self.sent.get() < enough {
            Verdict::Unsure
        } else {
            Verdict::Sways(sway)
        }
    }

    pub unsafe fn draw(&self, e: &ProtocolObject<dyn MTLRenderCommandEncoder>, b: &Batch, globals: (u64, u64)) {
        type Buf = ProtocolObject<dyn MTLBuffer>;
        unsafe {
            e.setRenderPipelineState(&self.pso);
            e.setVertexBuffer_offset_atIndex(Some(&*(globals.0 as *const Buf)), globals.1 as usize, self.globals_slot);
            e.setVertexBuffer_offset_atIndex(Some(&*(b.buffer as *const Buf)), 0, VERTEX_SLOT_TOP);
            e.setVertexBuffer_offset_atIndex(Some(&self.found), 0, FOUND_SLOT);
            let push = [b.region[0], b.region[1], b.region[2], 0.0, 0.0, 0.0, 0.0, 0.0];
            e.setVertexBytes_length_atIndex(NonNull::from(&push).cast(), 32, PUSH_SLOT);
            for &[_, count, base] in b.draws {
                // Every corner once, as a point.
                e.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Point, base as usize, count as usize / 6 * 4);
            }
        }
        self.sent.set(self.sent.get() + 1);
    }

    pub fn open(cb: &ProtocolObject<dyn MTLCommandBuffer>, screen: (u64, u64)) -> Option<Obj<dyn MTLRenderCommandEncoder>> {
        let d = MTLRenderPassDescriptor::new();
        d.setRenderTargetWidth(1);
        d.setRenderTargetHeight(1);
        d.setDefaultRasterSampleCount(1);
        let e = cb.renderCommandEncoderWithDescriptor(&d)?;
        let screen = [screen.0 as f32, screen.1 as f32];
        unsafe { e.setVertexBytes_length_atIndex(NonNull::from(&screen).cast(), 8, SCREEN_SLOT) };
        Some(e)
    }
}
