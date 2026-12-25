//! Number tables. The Java side sends plain Vulkan enum values, so this file is the only
//! place that knows how those map to Metal.
use objc2_metal::*;

pub fn pixel_format(vk: u32) -> Option<MTLPixelFormat> {
    use MTLPixelFormat as P;
    Some(match vk {
        9 => P::R8Unorm,
        10 => P::R8Snorm,
        13 => P::R8Uint,
        14 => P::R8Sint,
        16 => P::RG8Unorm,
        17 => P::RG8Snorm,
        20 => P::RG8Uint,
        21 => P::RG8Sint,
        37 => P::RGBA8Unorm,
        38 => P::RGBA8Snorm,
        41 => P::RGBA8Uint,
        42 => P::RGBA8Sint,
        44 => P::BGRA8Unorm,
        64 => P::RGB10A2Unorm,
        68 => P::RGB10A2Uint,
        70 => P::R16Unorm,
        71 => P::R16Snorm,
        74 => P::R16Uint,
        75 => P::R16Sint,
        76 => P::R16Float,
        77 => P::RG16Unorm,
        78 => P::RG16Snorm,
        81 => P::RG16Uint,
        82 => P::RG16Sint,
        83 => P::RG16Float,
        91 => P::RGBA16Unorm,
        92 => P::RGBA16Snorm,
        95 => P::RGBA16Uint,
        96 => P::RGBA16Sint,
        97 => P::RGBA16Float,
        98 => P::R32Uint,
        99 => P::R32Sint,
        100 => P::R32Float,
        101 => P::RG32Uint,
        102 => P::RG32Sint,
        103 => P::RG32Float,
        107 => P::RGBA32Uint,
        108 => P::RGBA32Sint,
        109 => P::RGBA32Float,
        122 => P::RG11B10Float,
        124 => P::Depth16Unorm,
        126 => P::Depth32Float,
        127 => P::Stencil8,
        // Apple GPUs have no 24 bit depth, so both packed formats use the 32 bit one.
        129 | 130 => P::Depth32Float_Stencil8,
        _ => return None,
    })
}

pub fn vertex_format(vk: u32) -> Option<MTLVertexFormat> {
    use MTLVertexFormat as V;
    Some(match vk {
        9 => V::UCharNormalized,
        10 => V::CharNormalized,
        13 => V::UChar,
        14 => V::Char,
        16 => V::UChar2Normalized,
        17 => V::Char2Normalized,
        20 => V::UChar2,
        21 => V::Char2,
        23 => V::UChar3Normalized,
        24 => V::Char3Normalized,
        27 => V::UChar3,
        28 => V::Char3,
        37 => V::UChar4Normalized,
        38 => V::Char4Normalized,
        41 => V::UChar4,
        42 => V::Char4,
        64 => V::UInt1010102Normalized,
        70 => V::UShortNormalized,
        71 => V::ShortNormalized,
        74 => V::UShort,
        75 => V::Short,
        76 => V::Half,
        77 => V::UShort2Normalized,
        78 => V::Short2Normalized,
        81 => V::UShort2,
        82 => V::Short2,
        83 => V::Half2,
        84 => V::UShort3Normalized,
        85 => V::Short3Normalized,
        88 => V::UShort3,
        89 => V::Short3,
        90 => V::Half3,
        91 => V::UShort4Normalized,
        92 => V::Short4Normalized,
        95 => V::UShort4,
        96 => V::Short4,
        97 => V::Half4,
        98 => V::UInt,
        99 => V::Int,
        100 => V::Float,
        101 => V::UInt2,
        102 => V::Int2,
        103 => V::Float2,
        104 => V::UInt3,
        105 => V::Int3,
        106 => V::Float3,
        107 => V::UInt4,
        108 => V::Int4,
        109 => V::Float4,
        _ => return None,
    })
}

pub fn blend_factor(vk: u64) -> MTLBlendFactor {
    use MTLBlendFactor as B;
    match vk {
        0 => B::Zero,
        1 => B::One,
        2 => B::SourceColor,
        3 => B::OneMinusSourceColor,
        4 => B::DestinationColor,
        5 => B::OneMinusDestinationColor,
        6 => B::SourceAlpha,
        7 => B::OneMinusSourceAlpha,
        8 => B::DestinationAlpha,
        9 => B::OneMinusDestinationAlpha,
        10 => B::BlendColor,
        11 => B::OneMinusBlendColor,
        12 => B::BlendAlpha,
        13 => B::OneMinusBlendAlpha,
        _ => B::SourceAlphaSaturated,
    }
}

/// Add, subtract, reverse subtract, min, max: same order in both APIs.
pub fn blend_op(vk: u64) -> MTLBlendOperation {
    MTLBlendOperation(vk as usize)
}

/// Never, less, equal, less-equal, greater, not-equal, greater-equal, always: same order too.
pub fn compare(vk: u64) -> MTLCompareFunction {
    MTLCompareFunction(vk as usize)
}

pub fn write_mask(vk: u64) -> MTLColorWriteMask {
    let mut m = MTLColorWriteMask::empty();
    if vk & 1 != 0 {
        m |= MTLColorWriteMask::Red;
    }
    if vk & 2 != 0 {
        m |= MTLColorWriteMask::Green;
    }
    if vk & 4 != 0 {
        m |= MTLColorWriteMask::Blue;
    }
    if vk & 8 != 0 {
        m |= MTLColorWriteMask::Alpha;
    }
    m
}

pub fn has_depth(f: MTLPixelFormat) -> bool {
    matches!(f, MTLPixelFormat::Depth16Unorm | MTLPixelFormat::Depth32Float | MTLPixelFormat::Depth32Float_Stencil8)
}
