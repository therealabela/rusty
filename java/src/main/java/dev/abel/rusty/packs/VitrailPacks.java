package dev.abel.rusty.packs;

import com.mojang.blaze3d.GpuFormat;
import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.shaders.ShaderSource;
import com.mojang.blaze3d.textures.GpuTexture;
import com.mojang.blaze3d.vertex.DefaultVertexFormat;
import com.mojang.blaze3d.vulkan.VulkanRenderPipeline;
import dev.abel.rusty.Packs;
import dev.abel.rusty.RustyDevice;
import dev.abel.rusty.RustyEncoder;
import dev.vitrail.glsl.SharedMemory;
import dev.vitrail.glsl.VendorExtensions;
import dev.vitrail.mixin.access.RenderPipelineAccessor;
import dev.vitrail.pack.model.ProgramStage;
import dev.vitrail.render.BufferBlending;
import dev.vitrail.render.EntityMesh;
import dev.vitrail.render.GeometryHold;
import dev.vitrail.render.GeometryStage;
import dev.vitrail.render.GlyphIntensity;
import dev.vitrail.render.MipmapCommands;
import dev.vitrail.render.PackChain;
import dev.vitrail.render.PackNames;
import dev.vitrail.render.RawLocals;
import dev.vitrail.render.StalePipelines;
import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.EnumSet;
import java.util.List;
import java.util.Set;
import net.minecraft.resources.Identifier;

/**
 * Vitrail loads shader packs and draws them through the game's own graphics layer, plus a few extras it normally asks
 * Vulkan for. This answers those with Rusty.
 */
public final class VitrailPacks extends Packs {
    /** What Rusty's shader translator understands, by the names Vitrail asks for. */
    private static final Set<String> EXTENSIONS = Set.of("VK_AMD_shader_trinary_minmax", "VK_AMD_gpu_shader_half_float", "VK_AMD_shader_image_load_store_lod");
    private static final int STORAGE_IMAGE = 2, BLIT_FROM = 1024, BLIT_TO = 2048, SMOOTH = 4096;
    private static boolean smoothFloats;

    public VitrailPacks(boolean smooth) {
        smoothFloats = smooth;
        BufferBlending.serve(true);
        GeometryStage.serve(false);
        VendorExtensions.serveMoltenVk(true);
        SharedMemory.serve(true);
        VendorExtensions.serve(EXTENSIONS::contains, name -> {});
        VendorExtensions.serveSubgroupStages(EnumSet.of(ProgramStage.FRAGMENT, ProgramStage.COMPUTE, ProgramStage.TESSELLATION_CONTROL));
    }

    /** What can be done with a texture format, in the bits Vulkan uses for the question. */
    public static boolean can(GpuFormat format, int bit) {
        boolean depth = format.hasDepthAspect() || format.hasStencilAspect();
        boolean whole = switch (format.componentType()) {
            case UINT_8, SINT_8, UINT_16, SINT_16, UINT_32, SINT_32 -> true;
            default -> false;
        };
        return switch (bit) {
            case SMOOTH -> !whole && (smoothFloats || !format.name().contains("32_FLOAT"));
            case BLIT_FROM, BLIT_TO -> !depth;
            case STORAGE_IMAGE -> false;
            default -> false;
        };
    }

    @Override
    protected RustyDevice device(long engine, ShaderSource shaders) {
        return new Device(engine, shaders);
    }

    @Override
    protected RustyEncoder encoder(RustyDevice device, long engine) {
        return new Encoder(device, engine);
    }

    @Override
    protected ByteBuffer polish(String file, ByteBuffer spirv) {
        RawLocals.begin();
        try {
            return PackNames.patch(file, RawLocals.patch(file, spirv));
        } finally {
            RawLocals.end();
        }
    }

    @Override
    protected boolean redOnly() {
        return GlyphIntensity.swizzling();
    }

    /** A resource reload drops every pipeline, but the pack stays loaded and only builds its own once. */
    @Override
    protected boolean keep(RenderPipeline pipeline) {
        int load = PackChain.liveLoad();
        Identifier id = pipeline.getLocation();
        return load != 0 && id.getNamespace().startsWith("vitrail") && id.getPath().startsWith("pipeline/pack/" + load + "/");
    }

    @Override
    protected void beforeCopy() {
        GeometryHold.flushIdle(() -> "Rusty fills a new buffer");
    }

    private static final class Device extends RustyDevice implements StalePipelines {
        Device(long engine, ShaderSource shaders) {
            super(engine, shaders);
        }

        /** The mesh of mobs and items changes shape with a pack, so their pipelines have to be made again. */
        @Override
        public List<RenderPipeline> vitrail$dropEntityPipelines() {
            return this.drop(p -> EntityMesh.movingBlock(p) || Arrays.asList(((RenderPipelineAccessor) p).vitrail$declaredFormats()).contains(DefaultVertexFormat.ENTITY));
        }

        @Override
        public boolean vitrail$adopt(RenderPipeline pipeline, VulkanRenderPipeline compiled) {
            return false;
        }
    }

    private static final class Encoder extends RustyEncoder implements MipmapCommands {
        Encoder(RustyDevice device, long engine) {
            super(device, engine);
        }

        @Override
        public boolean vitrail$generateMipmaps(GpuTexture texture) {
            return this.mipmaps(texture);
        }

        @Override
        public boolean vitrail$viewport(int width, int height) {
            return this.viewport(width, height);
        }
    }
}
