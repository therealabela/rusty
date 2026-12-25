use crate::formats::*;
use crate::{Dev, Obj};
use objc2::rc::Retained;
use objc2::{AnyThread, Message};
use objc2_foundation::{NSCopying, NSString};
use objc2_metal::*;
use std::sync::{Arc, OnceLock};

/// Metal has 31 buffer slots. Uniforms count up from 0, vertex buffers count down from 30.
pub const VERTEX_SLOT_TOP: usize = 30;
/// Sodium's push constants.
pub const PUSH_SLOT: usize = 25;

#[derive(Clone, Copy, PartialEq)]
pub enum Topology {
    Plain(MTLPrimitiveType),
    /// Metal has no triangle fans, so these get rewritten as indexed triangles.
    Fan,
}

pub struct Pipeline {
    desc: Retained<MTLRenderPipelineDescriptor>,
    /// One compiled state per depth format this pipeline has been used with.
    variants: Vec<(MTLPixelFormat, Obj<dyn MTLRenderPipelineState>)>,
    pub depth_on: Obj<dyn MTLDepthStencilState>,
    pub depth_off: Obj<dyn MTLDepthStencilState>,
    /// For terrain drawn late by the culler: solid faces lose ties, so they never cover a grass overlay.
    pub depth_late: Obj<dyn MTLDepthStencilState>,
    pub cull: MTLCullMode,
    pub fill: MTLTriangleFillMode,
    pub bias: (f32, f32),
    pub topology: Topology,
    /// Depth test, depth write, blending: only for tools that explain a frame.
    pub depth: (MTLCompareFunction, bool, bool),
    /// Sodium's chunk shader. Its draws can be culled.
    pub terrain: bool,
    /// The same for a shader pack's chunk shader, with the camera it uses.
    pub lens: Option<crate::cull::Lens>,
    pub layout: crate::cull::Layout,
    /// Which slot its u_Globals block sits in.
    pub globals_slot: usize,
    /// The game's cloud shader: the slots of its settings and its projection.
    pub clouds: Option<[usize; 2]>,
    /// Sodium Extra's fog: the shader's text, the slot of its settings and how far in they are.
    fog: Option<(Arc<str>, usize, usize)>,
    /// Versions built for one fog shape. Empty until the background thread is done, None if it failed.
    fogs: Vec<((MTLPixelFormat, u32), Arc<OnceLock<Option<Shared>>>)>,
}

/// Metal allows its devices, descriptors and finished states to move between threads.
struct Shared(Obj<dyn MTLRenderPipelineState>);
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}
struct Job(Obj<dyn MTLDevice>, Retained<MTLRenderPipelineDescriptor>);
unsafe impl Send for Job {}

struct Words<'a>(&'a [u64], usize);
impl Words<'_> {
    fn next(&mut self) -> u64 {
        let v = self.0[self.1];
        self.1 += 1;
        v
    }
}

pub fn compile(dev: &Dev, src: &str, what: &str) -> Result<Obj<dyn MTLFunction>, String> {
    let opts = MTLCompileOptions::new();
    opts.setLanguageVersion(MTLLanguageVersion::Version3_0);
    opts.setPreserveInvariance(true);
    let lib = dev
        .newLibraryWithSource_options_error(&NSString::from_str(src), Some(&opts))
        .map_err(|e| format!("{what} shader: {}", e.localizedDescription()))?;
    lib.newFunctionWithName(&NSString::from_str("main0"))
        .ok_or_else(|| format!("{what} shader has no main0"))
}

fn set_depth(d: &MTLRenderPipelineDescriptor, depth: MTLPixelFormat) {
    d.setDepthAttachmentPixelFormat(depth);
    d.setStencilAttachmentPixelFormat(if depth == MTLPixelFormat::Depth32Float_Stencil8 { depth } else { MTLPixelFormat::Invalid });
}

/// Reads the number out of "name [[buffer(3)]]" in a translated shader.
fn slot_of(src: &str, what: &str) -> usize {
    let after = src.split(what).nth(1).unwrap_or("");
    let digits = after.split("[[buffer(").nth(1).unwrap_or("");
    digits.split(')').next().and_then(|d| d.parse().ok()).unwrap_or(0)
}

/// Only answers for a cloud shader that puts its cells where the culler expects them. If a mod changes that, clouds are
/// drawn plainly.
fn cloud_slots(vs: &str) -> Option<[usize; 2]> {
    let known = [
        "struct CloudInfo\n{\n    float4 CloudColor;\n    float3 CloudOffset;\n    float3 CellSize;\n};",
        "struct Projection\n{\n    float4x4 ProjMat;",
        ".CellSize)) + _",
        ".CloudOffset;",
        "* float4(pos, 1.0);",
    ];
    known.iter().all(|k| vs.contains(k)).then(|| [slot_of(vs, "constant CloudInfo& "), slot_of(vs, "constant Projection& ")])
}

pub fn depth_state(dev: &Dev, op: MTLCompareFunction, write: bool) -> Obj<dyn MTLDepthStencilState> {
    let d = MTLDepthStencilDescriptor::new();
    d.setDepthCompareFunction(op);
    d.setDepthWriteEnabled(write);
    dev.newDepthStencilStateWithDescriptor(&d).expect("depth state")
}

impl Pipeline {
    pub fn new(dev: &Dev, words: &[u64], vs: &str, fs: &str) -> Result<Pipeline, String> {
        let mut w = Words(words, 0);
        let topology = match w.next() {
            0 => Topology::Plain(MTLPrimitiveType::Point),
            1 => Topology::Plain(MTLPrimitiveType::Line),
            2 => Topology::Plain(MTLPrimitiveType::LineStrip),
            3 => Topology::Plain(MTLPrimitiveType::Triangle),
            4 => Topology::Plain(MTLPrimitiveType::TriangleStrip),
            5 => Topology::Fan,
            t => return Err(format!("unknown topology {t}")),
        };
        let fill = if w.next() == 1 { MTLTriangleFillMode::Lines } else { MTLTriangleFillMode::Fill };
        let cull = if w.next() != 0 { MTLCullMode::Back } else { MTLCullMode::None };
        let has_depth_state = w.next() != 0;
        let (op, write) = (compare(w.next()), w.next() != 0);
        let bias_const = f32::from_bits(w.next() as u32);
        let bias_slope = f32::from_bits(w.next() as u32);
        // Same rule as the game's own Vulkan backend: both have to be set for bias to turn on.
        let bias = if bias_const != 0.0 && bias_slope != 0.0 { (bias_const, bias_slope) } else { (0.0, 0.0) };

        let desc = MTLRenderPipelineDescriptor::new();
        let vf = compile(dev, vs, "vertex")?;
        let ff = compile(dev, fs, "fragment")?;
        desc.setVertexFunction(Some(&vf));
        desc.setFragmentFunction(Some(&ff));

        let colors = desc.colorAttachments();
        let mut blends = false;
        for i in 0..w.next() as usize {
            let (fmt, mask, blend) = (w.next() as u32, w.next(), w.next() != 0);
            let f: [u64; 6] = std::array::from_fn(|_| w.next());
            if fmt == 0 {
                continue;
            }
            let c = unsafe { colors.objectAtIndexedSubscript(i) };
            c.setPixelFormat(pixel_format(fmt).ok_or_else(|| format!("color format {fmt} not supported"))?);
            c.setWriteMask(write_mask(mask));
            c.setBlendingEnabled(blend);
            blends |= blend;
            if blend {
                c.setSourceRGBBlendFactor(blend_factor(f[0]));
                c.setDestinationRGBBlendFactor(blend_factor(f[1]));
                c.setRgbBlendOperation(blend_op(f[2]));
                c.setSourceAlphaBlendFactor(blend_factor(f[3]));
                c.setDestinationAlphaBlendFactor(blend_factor(f[4]));
                c.setAlphaBlendOperation(blend_op(f[5]));
            }
        }

        let mut lens = crate::cull::Lens::new(dev, vs);
        let mut layout = crate::cull::Layout::PLAIN;
        let id_at = vs.split(" a_BlockId [[attribute(").nth(1).and_then(|d| d.split(')').next()?.parse().ok());
        let vd = MTLVertexDescriptor::new();
        for _ in 0..w.next() {
            let (slot, stride, step) = (w.next() as usize, w.next() as usize, w.next() as usize);
            if lens.is_some() && slot == 0 {
                layout.words = stride as u32 / 4;
            }
            let l = unsafe { vd.layouts().objectAtIndexedSubscript(VERTEX_SLOT_TOP - slot) };
            unsafe { l.setStride(stride) };
            if step > 0 {
                l.setStepFunction(MTLVertexStepFunction::PerInstance);
                unsafe { l.setStepRate(step) };
            }
        }
        for _ in 0..w.next() {
            let (loc, slot, off, fmt) = (w.next() as usize, w.next() as usize, w.next() as usize, w.next() as u32);
            if lens.is_some() && id_at == Some(loc) {
                layout.id = off as u32 / 4;
            }
            let a = unsafe { vd.attributes().objectAtIndexedSubscript(loc) };
            a.setFormat(vertex_format(fmt).ok_or_else(|| format!("vertex format {fmt} not supported"))?);
            unsafe {
                a.setOffset(off);
                a.setBufferIndex(VERTEX_SLOT_TOP - slot);
            }
        }
        desc.setVertexDescriptor(Some(&vd));
        let globals_slot = if lens.is_some() { slot_of(vs.rsplit("\nvertex ").next().unwrap_or(""), "constant OfGlobals& ") } else { slot_of(vs, "constant u_Globals& ") };
        if let Some(l) = &mut lens
            && has_depth_state
            && write
            && !blends
            && op == MTLCompareFunction::GreaterEqual
        {
            l.probe = crate::probe::Probe::new(dev, vs, &vd, globals_slot);
        }

        let always_off = depth_state(dev, MTLCompareFunction::Always, false);
        let mut p = Pipeline {
            desc,
            variants: Vec::with_capacity(2),
            depth_on: if has_depth_state { depth_state(dev, op, write) } else { always_off.clone() },
            depth_off: always_off,
            depth_late: depth_state(dev, if fs.contains("discard_fragment") { op } else { MTLCompareFunction::Greater }, write),
            cull,
            fill,
            bias,
            topology,
            depth: (op, has_depth_state && write, blends),
            terrain: vs.contains("u_SectionTimeInfo") && vs.contains("u_RegionOffset"),
            globals_slot,
            lens,
            layout,
            clouds: cloud_slots(vs),
            fog: crate::fog::place(fs).map(|at| (fs.into(), slot_of(fs, "constant u_Globals& "), at)),
            fogs: vec![],
        };
        // Build the common variant now so a broken shader is reported at load, not mid-frame.
        p.state(dev, MTLPixelFormat::Depth32Float)?;
        Ok(p)
    }

    /// Solid terrain: writes depth, blends nothing.
    pub fn cullable(&self) -> bool {
        (self.terrain || self.lens.as_ref().is_some_and(|l| l.probe.is_some())) && self.depth.1 && !self.depth.2 && self.depth.0 == MTLCompareFunction::GreaterEqual
    }

    /// See-through, but still hidden by whatever is in front of it.
    pub fn late(&self) -> bool {
        self.depth.2 && self.depth.0 == MTLCompareFunction::GreaterEqual && self.bias == (0.0, 0.0) && self.topology == Topology::Plain(MTLPrimitiveType::Triangle)
    }

    pub fn describe(&self) -> String {
        let (op, write, blend) = self.depth;
        format!("depth op {} write {write} blend {blend} cull {} bias {:?} terrain {} layout {:?}", op.0, self.cull.0, self.bias, self.terrain || self.lens.is_some(), self.layout)
    }

    pub fn fog_place(&self) -> Option<(usize, usize)> {
        self.fog.as_ref().map(|(_, slot, at)| (*slot, *at))
    }

    /// The version built for this fog shape, once it is ready. The first call starts building it.
    pub fn state_for(&mut self, dev: &Dev, depth: MTLPixelFormat, shape: Option<u32>, wait: bool) -> Result<Obj<dyn MTLRenderPipelineState>, String> {
        self.state(dev, depth)?;
        if let (Some(shape), Some((fs, ..))) = (shape, &self.fog) {
            let i = self.fogs.iter().position(|(k, _)| *k == (depth, shape)).unwrap_or_else(|| {
                let cell = Arc::new(OnceLock::new());
                self.fogs.push(((depth, shape), cell.clone()));
                // `state` may have found an older variant, so say again which format this is for.
                let d: Retained<MTLRenderPipelineDescriptor> = self.desc.copy();
                set_depth(&d, depth);
                let (job, fs) = (Job(dev.retain(), d), fs.clone());
                let work = move || objc2::rc::autoreleasepool(|_| {
                    let job = job;
                    let built = compile(&job.0, &crate::fog::build_for(&fs, shape), "fog").and_then(|f| {
                        job.1.setFragmentFunction(Some(&f));
                        job.0.newRenderPipelineStateWithDescriptor_error(&job.1).map_err(|e| e.localizedDescription().to_string())
                    });
                    match &built {
                        Ok(_) => eprintln!("[Rusty] terrain shader ready for fog shape {shape}"),
                        Err(e) => eprintln!("[Rusty] keeping the original fog shader: {e}"),
                    }
                    let _ = cell.set(built.ok().map(Shared));
                });
                if wait { work() } else { drop(std::thread::Builder::new().name("Rusty shaders".into()).spawn(work)) }
                self.fogs.len() - 1
            });
            if let Some(Some(s)) = self.fogs[i].1.get() {
                return Ok(s.0.clone());
            }
        }
        self.state(dev, depth).cloned()
    }

    pub fn state(&mut self, dev: &Dev, depth: MTLPixelFormat) -> Result<&Obj<dyn MTLRenderPipelineState>, String> {
        if let Some(i) = self.variants.iter().position(|(f, _)| *f == depth) {
            return Ok(&self.variants[i].1);
        }
        set_depth(&self.desc, depth);
        let s = dev
            .newRenderPipelineStateWithDescriptor_error(&self.desc)
            .map_err(|e| format!("pipeline: {}", e.localizedDescription()))?;
        self.variants.push((depth, s));
        Ok(&self.variants.last().unwrap().1)
    }
}

/// Rusty's own small shaders: putting the finished frame on screen, and clearing part of a target.
const BUILTIN: &str = r#"
#include <metal_stdlib>
using namespace metal;
struct V { float4 pos [[position]]; };
vertex V full_vs(uint id [[vertex_id]], constant float &z [[buffer(0)]]) {
    float2 p = float2((id << 1) & 2, id & 2) * 2.0 - 1.0;
    return { float4(p, z, 1.0) };
}
fragment float4 present_fs(V in [[stage_in]], texture2d<float> src [[texture(0)]], constant uint2 &size [[buffer(0)]]) {
    uint2 p = uint2(in.pos.xy);
    if (p.x >= size.x || p.y >= size.y) return float4(0, 0, 0, 1);
    return float4(src.read(uint2(p.x, size.y - 1 - p.y)).rgb, 1.0);
}
fragment float4 clear_fs(constant float4 &c [[buffer(0)]]) { return c; }
"#;

pub struct Builtins {
    lib: Obj<dyn MTLLibrary>,
    pub present: Obj<dyn MTLRenderPipelineState>,
    pub depth_write: Obj<dyn MTLDepthStencilState>,
    pub offscreen: Option<Obj<dyn MTLTexture>>,
    clears: Vec<((MTLPixelFormat, MTLPixelFormat, bool), Obj<dyn MTLRenderPipelineState>)>,
}

impl Builtins {
    pub fn new(dev: &Dev) -> Result<Self, String> {
        let lib = dev
            .newLibraryWithSource_options_error(&NSString::from_str(BUILTIN), None)
            .map_err(|e| e.localizedDescription().to_string())?;
        let present = Self::build(dev, &lib, "present_fs", MTLPixelFormat::BGRA8Unorm, MTLPixelFormat::Invalid)?;
        Ok(Self { lib, present, depth_write: depth_state(dev, MTLCompareFunction::Always, true), offscreen: None, clears: vec![] })
    }

    fn build(
        dev: &Dev,
        lib: &Obj<dyn MTLLibrary>,
        fs: &str,
        color: MTLPixelFormat,
        depth: MTLPixelFormat,
    ) -> Result<Obj<dyn MTLRenderPipelineState>, String> {
        let d = MTLRenderPipelineDescriptor::init(MTLRenderPipelineDescriptor::alloc());
        d.setVertexFunction(lib.newFunctionWithName(&NSString::from_str("full_vs")).as_deref());
        let c = unsafe { d.colorAttachments().objectAtIndexedSubscript(0) };
        c.setPixelFormat(color);
        if fs.is_empty() {
            c.setWriteMask(MTLColorWriteMask::None);
        } else {
            d.setFragmentFunction(lib.newFunctionWithName(&NSString::from_str(fs)).as_deref());
        }
        d.setDepthAttachmentPixelFormat(depth);
        if depth == MTLPixelFormat::Depth32Float_Stencil8 {
            d.setStencilAttachmentPixelFormat(depth);
        }
        dev.newRenderPipelineStateWithDescriptor_error(&d).map_err(|e| e.localizedDescription().to_string())
    }

    pub fn offscreen(&mut self, dev: &Dev, w: u64, h: u64) -> Obj<dyn MTLTexture> {
        self.offscreen
            .get_or_insert_with(|| {
                let d = MTLTextureDescriptor::new();
                unsafe {
                    d.setWidth(w as usize);
                    d.setHeight(h as usize);
                }
                d.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
                d.setUsage(MTLTextureUsage::RenderTarget);
                d.setStorageMode(MTLStorageMode::Private);
                dev.newTextureWithDescriptor(&d).expect("offscreen texture")
            })
            .clone()
    }

    pub fn clear(&mut self, dev: &Dev, color: MTLPixelFormat, depth: MTLPixelFormat, paint: bool) -> Obj<dyn MTLRenderPipelineState> {
        if let Some((_, s)) = self.clears.iter().find(|(k, _)| *k == (color, depth, paint)) {
            return s.clone();
        }
        let s = Self::build(dev, &self.lib, if paint { "clear_fs" } else { "" }, color, depth).expect("clear pipeline");
        self.clears.push(((color, depth, paint), s.clone()));
        s
    }
}
