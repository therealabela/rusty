package dev.abel.rusty;

import com.mojang.blaze3d.pipeline.BlendFunction;
import com.mojang.blaze3d.pipeline.ColorTargetState;
import com.mojang.blaze3d.pipeline.CompiledRenderPipeline;
import com.mojang.blaze3d.pipeline.DepthStencilState;
import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.vertex.VertexFormat;
import com.mojang.blaze3d.vulkan.VulkanConst;
import it.unimi.dsi.fastutil.longs.LongArrayList;
import java.util.List;

/** A pipeline on the Rust side, plus what each of its slots is called on the Minecraft side. */
final class RustyPipeline implements CompiledRenderPipeline {
    static final RustyPipeline INVALID = new RustyPipeline(0L, List.of());
    final long handle;
    final Shaders.Binding[] bindings;

    RustyPipeline(long handle, List<Shaders.Binding> bindings) {
        this.handle = handle;
        this.bindings = bindings.toArray(new Shaders.Binding[0]);
    }

    @Override
    public boolean isValid() {
        return this.handle != 0L;
    }

    /** Same order as Pipeline::new reads it. */
    static long[] describe(RenderPipeline p, List<Shaders.Attribute> attributes) {
        LongArrayList w = new LongArrayList();
        w.add(VulkanConst.toVk(p.getPrimitiveTopology()));
        w.add(VulkanConst.toVk(p.getPolygonMode()));
        w.add(p.isCull() ? 1 : 0);
        DepthStencilState d = p.getDepthStencilState();
        w.add(d != null ? 1 : 0);
        w.add(d != null ? VulkanConst.toVk(d.depthTest()) : 7);
        w.add(d != null && d.writeDepth() ? 1 : 0);
        w.add(Float.floatToRawIntBits(d != null ? d.depthBiasConstant() : 0));
        w.add(Float.floatToRawIntBits(d != null ? d.depthBiasScaleFactor() : 0));
        ColorTargetState[] colors = p.getColorTargetStates();
        w.add(colors.length);
        for (ColorTargetState c : colors) {
            BlendFunction b = c == null ? null : c.blendFunction().orElse(null);
            w.add(c == null ? 0 : VulkanConst.toVk(c.format()));
            w.add(c == null ? 0 : VulkanConst.toVk(c));
            w.add(b == null ? 0 : 1);
            w.add(b == null ? 0 : VulkanConst.toVk(b.color().sourceFactor()));
            w.add(b == null ? 0 : VulkanConst.toVk(b.color().destFactor()));
            w.add(b == null ? 0 : VulkanConst.toVk(b.color().op()));
            w.add(b == null ? 0 : VulkanConst.toVk(b.alpha().sourceFactor()));
            w.add(b == null ? 0 : VulkanConst.toVk(b.alpha().destFactor()));
            w.add(b == null ? 0 : VulkanConst.toVk(b.alpha().op()));
        }
        // Metal rejects a vertex layout that no attribute reads from, so only list the ones in use.
        VertexFormat[] formats = p.getVertexFormatBindings();
        int[] used = attributes.stream().mapToInt(Shaders.Attribute::slot).distinct().toArray();
        w.add(used.length);
        for (int slot : used) {
            w.add(slot);
            w.add(formats[slot].getVertexSize());
            w.add(formats[slot].getStepRate());
        }
        w.add(attributes.size());
        for (Shaders.Attribute a : attributes) {
            w.add(a.location());
            w.add(a.slot());
            w.add(a.offset());
            w.add(a.format());
        }
        return w.toLongArray();
    }
}
