package dev.abel.rusty;

import com.mojang.blaze3d.IndexType;
import com.mojang.blaze3d.buffers.GpuBuffer;
import com.mojang.blaze3d.buffers.GpuBufferSlice;
import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.systems.GpuQueryPool;
import com.mojang.blaze3d.systems.RenderPass;
import com.mojang.blaze3d.systems.RenderPassBackend;
import com.mojang.blaze3d.textures.GpuSampler;
import com.mojang.blaze3d.textures.GpuTextureView;
import java.nio.IntBuffer;
import java.util.Collection;
import java.util.HashMap;
import java.util.function.Supplier;
import org.lwjgl.PointerBuffer;
import org.lwjgl.system.MemoryUtil;

public final class RustyPass implements RenderPassBackend {
    private record Bound(RustyTexture.View view, RustySampler sampler) {
    }

    private final RustyDevice device;
    private final RustyEncoder encoder;
    private final Commands out;
    private final RenderPass.RenderArea area;
    private final HashMap<String, GpuBufferSlice> uniforms = new HashMap<>();
    private final HashMap<String, Bound> textures = new HashMap<>();
    private RustyPipeline pipeline;
    private boolean dirty;

    RustyPass(RustyDevice device, RustyEncoder encoder, RenderPass.RenderArea area) {
        this.device = device;
        this.encoder = encoder;
        this.out = encoder.out;
        this.area = area;
    }

    private long use(GpuBuffer buffer) {
        RustyBuffer b = (RustyBuffer) buffer;
        b.lastUse = this.encoder.current();
        return b.handle;
    }

    @Override
    public void pushDebugGroup(Supplier<String> label) {
    }

    @Override
    public void popDebugGroup() {
    }

    @Override
    public void setPipeline(RenderPipeline pipeline) {
        this.pipeline = this.device.pipeline(pipeline);
        if (!this.pipeline.isValid()) {
            throw new IllegalStateException("Pipeline " + pipeline.getLocation() + " did not build, look for shader errors above");
        }
        this.dirty = true;
        this.out.put(Commands.PIPELINE, this.pipeline.handle);
    }

    @Override
    public void bindTexture(String name, GpuTextureView view, GpuSampler sampler) {
        if (view != null && sampler != null) {
            this.textures.put(name, new Bound((RustyTexture.View) view, (RustySampler) sampler));
            this.dirty = true;
        } else if (view == null && sampler == null) {
            this.textures.remove(name);
        } else {
            throw new IllegalArgumentException("A texture and its sampler have to be set together");
        }
    }

    @Override
    public void setUniform(String name, GpuBuffer value) {
        this.setUniform(name, new GpuBufferSlice(value, 0, value.size()));
    }

    @Override
    public void setUniform(String name, GpuBufferSlice value) {
        this.uniforms.put(name, value);
        this.dirty = true;
    }

    /** Sodium sends a few numbers per region this way. */
    public void pushConstants(long address, int bytes) {
        this.out.put(Commands.PUSH, bytes);
        this.out.bytes(address, bytes);
    }

    @Override
    public void enableScissor(int x, int y, int width, int height) {
        this.out.put(Commands.SCISSOR, x, y, width, height);
    }

    @Override
    public void disableScissor() {
        this.enableScissor(this.area.x(), this.area.y(), this.area.width(), this.area.height());
    }

    @Override
    public void setVertexBuffer(int slot, GpuBufferSlice buffer) {
        this.out.put(Commands.VERTEX, slot, buffer == null ? 0 : this.use(buffer.buffer()), buffer == null ? 0 : buffer.offset());
    }

    @Override
    public void setIndexBuffer(GpuBuffer buffer, IndexType type) {
        this.out.put(Commands.INDEX, this.use(buffer), type == IndexType.INT ? 1 : 0);
    }

    private void ready() {
        if (this.pipeline == null) {
            throw new IllegalStateException("Nothing can be drawn without a working pipeline");
        }
        if (!this.dirty) {
            return;
        }
        Shaders.Binding[] all = this.pipeline.bindings;
        for (int i = 0; i < all.length; i++) {
            Shaders.Binding b = all[i];
            long at = i | b.stages();
            if (b.kind() == Shaders.KIND_TEXTURE) {
                Bound t = this.textures.get(b.name());
                if (t == null) {
                    throw new IllegalStateException("Missing sampler " + b.name());
                }
                // One stage may compare with a texture that the other one reads.
                if (b.stages() != b.compares()) {
                    this.out.put(Commands.TEXTURE, at & ~(long) b.compares(), t.view.handle, t.sampler.handle);
                }
                if (b.compares() != 0) {
                    this.out.put(Commands.TEXTURE, i | b.compares(), t.view.handle, this.device.shadowSampler());
                }
            } else {
                GpuBufferSlice s = this.uniforms.get(b.name());
                if (s == null) {
                    throw new IllegalStateException("The shader needs a value nobody set: " + b.name());
                }
                if (b.kind() == Shaders.KIND_BUFFER) {
                    this.out.put(Commands.BUFFER, at, this.use(s.buffer()), s.offset());
                } else {
                    this.out.put(Commands.TEXEL, at, this.use(s.buffer()), s.offset(), s.length(), b.texelFormat());
                }
            }
        }
        this.dirty = false;
    }

    @Override
    public void drawIndexed(int indexCount, int instanceCount, int firstIndex, int vertexOffset, int firstInstance) {
        this.ready();
        this.out.put(Commands.DRAW_INDEXED, indexCount, instanceCount, firstIndex, vertexOffset, firstInstance);
    }

    @Override
    public void multiDrawIndexed(IntBuffer draws, int instanceCount, int firstInstance, int drawCount) {
        this.ready();
        this.out.put(Commands.MULTI_INDEXED, instanceCount, firstInstance, drawCount);
        this.out.bytes(MemoryUtil.memAddress(draws), drawCount * 12);
    }

    @Override
    public void multiDrawIndexed(PointerBuffer firstIndexOffsets, IntBuffer indexCounts, IntBuffer vertexOffsets, int drawCount) {
        throw new UnsupportedOperationException("Rusty does not offer the multiDrawDirectSeparate feature");
    }

    @Override
    public void drawIndexedIndirect(GpuBufferSlice commands, int drawCount) {
        this.ready();
        this.out.put(Commands.INDEXED_INDIRECT, this.use(commands.buffer()), commands.offset(), drawCount);
    }

    @Override
    public <T> void drawMultipleIndexed(Collection<RenderPass.Draw<T>> draws, GpuBuffer defaultIndexBuffer, IndexType defaultIndexType, Collection<String> dynamicUniforms, T uniformArgument) {
        for (RenderPass.Draw<T> draw : draws) {
            if (draw.uniformUploaderConsumer() != null) {
                draw.uniformUploaderConsumer().accept(uniformArgument, this::setUniform);
            }
            this.setIndexBuffer(draw.indexBuffer() == null ? defaultIndexBuffer : draw.indexBuffer(), draw.indexType() == null ? defaultIndexType : draw.indexType());
            this.setVertexBuffer(draw.slot(), draw.vertexBuffer().slice());
            this.drawIndexed(draw.indexCount(), 1, draw.firstIndex(), draw.baseVertex(), 0);
        }
    }

    @Override
    public void draw(int vertexCount, int instanceCount, int firstVertex, int firstInstance) {
        this.ready();
        this.out.put(Commands.DRAW, vertexCount, instanceCount, firstVertex, firstInstance);
    }

    @Override
    public void multiDraw(IntBuffer draws, int instanceCount, int firstInstance, int drawCount) {
        this.ready();
        this.out.put(Commands.MULTI, instanceCount, firstInstance, drawCount);
        this.out.bytes(MemoryUtil.memAddress(draws), drawCount * 8);
    }

    @Override
    public void multiDraw(IntBuffer firstVertices, IntBuffer vertexCounts, int drawCount) {
        throw new UnsupportedOperationException("Rusty does not offer the multiDrawDirectSeparate feature");
    }

    @Override
    public void drawIndirect(GpuBufferSlice commands, int drawCount) {
        this.ready();
        this.out.put(Commands.INDIRECT, this.use(commands.buffer()), commands.offset(), drawCount);
    }

    @Override
    public void writeTimestamp(GpuQueryPool pool, int index) {
        this.encoder.writeTimestamp(pool, index);
    }
}
