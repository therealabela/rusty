package dev.abel.rusty;

import com.mojang.blaze3d.buffers.GpuBuffer;
import com.mojang.blaze3d.buffers.GpuBufferSlice;
import com.mojang.blaze3d.buffers.GpuFence;
import com.mojang.blaze3d.systems.CommandEncoderBackend;
import com.mojang.blaze3d.systems.GpuQueryPool;
import com.mojang.blaze3d.systems.RenderPassBackend;
import com.mojang.blaze3d.systems.RenderPassDescriptor;
import com.mojang.blaze3d.systems.TransientMemory;
import com.mojang.blaze3d.textures.GpuTexture;
import com.mojang.blaze3d.textures.GpuTextureView;
import com.mojang.logging.LogUtils;
import java.nio.ByteBuffer;
import java.util.ArrayDeque;
import java.util.List;
import java.util.Optional;
import java.util.OptionalDouble;
import org.joml.Vector4fc;
import org.lwjgl.system.MemoryUtil;
import org.slf4j.Logger;

public class RustyEncoder implements CommandEncoderBackend {
    private static final Logger LOGGER = LogUtils.getLogger();
    private static final long TIMEOUT_NS = 5_000_000_000L;

    private record Callback(long submit, Runnable run) {
    }

    final Commands out = new Commands();
    private final RustyDevice device;
    private final long engine;
    private final RustyMemory memory;
    private final ArrayDeque<Callback> callbacks = new ArrayDeque<>();
    /** The number the next submit will get. Rust counts the same way. */
    private long current = 1;
    private long completed = 0;
    private boolean inPass;
    private int complaints;

    protected RustyEncoder(RustyDevice device, long engine) {
        this.device = device;
        this.engine = engine;
        this.memory = new RustyMemory(engine, this);
    }

    long current() {
        return this.current;
    }

    /** Lets go of a Metal object once everything recorded so far is done with it. */
    void release(long handle) {
        if (handle != 0) {
            this.out.put(Commands.RELEASE, handle);
        }
    }

    boolean isDone(long submit) {
        if (submit <= this.completed) {
            return true;
        }
        if (submit < this.current && Native.await(this.engine, submit, 0)) {
            this.completed = submit;
            return true;
        }
        return false;
    }

    private boolean await(long submit, long timeoutNs) {
        if (this.isDone(submit)) {
            return true;
        }
        if (timeoutNs == 0) {
            return false;
        }
        if (submit >= this.current) {
            throw new IllegalStateException("This fence belongs to work that was not sent yet");
        }
        if (Native.await(this.engine, submit, timeoutNs)) {
            this.completed = Math.max(this.completed, submit);
            return true;
        }
        return false;
    }

    @Override
    public void submit() {
        long number = Native.submit(this.engine, this.out.address(), this.out.words());
        if (number != this.current) {
            throw new IllegalStateException("Rusty lost count of frames: " + number + " is not " + this.current);
        }
        this.out.flip();
        this.memory.endSubmit(this.current);
        this.current++;
        // One frame on the GPU while the next is built, same as the game's Vulkan backend.
        boolean done = this.await(this.current - 2, TIMEOUT_NS);
        this.complain();
        if (!done) {
            throw new IllegalStateException("The GPU took more than 5 seconds on one frame");
        }
        this.memory.completed(this.completed);
        while (!this.callbacks.isEmpty() && this.callbacks.peek().submit <= this.completed) {
            this.callbacks.pop().run.run();
        }
    }

    void complain() {
        String error;
        while ((error = Native.nextError(this.engine)) != null) {
            if (this.complaints++ < 50) {
                LOGGER.error("[Rusty] {}", error);
            }
        }
    }

    /** Fills the smaller sizes of a texture from the biggest. */
    protected boolean mipmaps(GpuTexture texture) {
        if (this.inPass || texture.isClosed() || texture.getMipLevels() < 2 || texture.getFormat().hasDepthAspect()) {
            return false;
        }
        this.out.put(Commands.MIPMAPS, tex(texture));
        return true;
    }

    /** Draws on only a part of the target, until the pass ends. */
    protected boolean viewport(int width, int height) {
        if (!this.inPass || width <= 0 || height <= 0) {
            return false;
        }
        this.out.put(Commands.VIEWPORT, width, height);
        return true;
    }

    void finish() {
        this.submit();
        this.await(this.current - 1, TIMEOUT_NS);
    }

    @Override
    public TransientMemory transientMemory() {
        return this.memory;
    }

    @Override
    public RenderPassBackend createRenderPass(RenderPassDescriptor d) {
        List<RenderPassDescriptor.Attachment<Optional<Vector4fc>>> colors = d.colorAttachments();
        int w = 0;
        int h = 0;
        this.out.put(Commands.BEGIN_PASS, colors.size());
        for (RenderPassDescriptor.Attachment<Optional<Vector4fc>> c : colors) {
            if (c == null) {
                this.out.put(0, 0, 0, 0, 0);
                continue;
            }
            RustyTexture.View view = (RustyTexture.View) c.textureView();
            w = view.getWidth(0);
            h = view.getHeight(0);
            Vector4fc clear = c.clearValue().orElse(null);
            if (clear == null) {
                this.out.put(view.handle, 0, 0, 0, 0);
            } else {
                this.out.put(view.handle, 0, 1, Commands.pair(clear.x(), clear.y()), Commands.pair(clear.z(), clear.w()));
            }
        }
        RenderPassDescriptor.Attachment<OptionalDouble> depth = d.depthAttachment();
        if (depth == null) {
            this.out.put(0, 0, 0, 0);
        } else {
            RustyTexture.View view = (RustyTexture.View) depth.textureView();
            if (colors.isEmpty()) {
                w = view.getWidth(0);
                h = view.getHeight(0);
            }
            OptionalDouble clear = depth.clearValue();
            this.out.put(view.handle, 0, clear.isPresent() ? 1 : 0, Double.doubleToRawLongBits(clear.orElse(0)));
        }
        this.out.put(w, h, d.renderArea.x(), d.renderArea.y(), d.renderArea.width(), d.renderArea.height());
        this.inPass = true;
        return new RustyPass(this.device, this, d.renderArea);
    }

    @Override
    public void submitRenderPass() {
        if (!this.inPass) {
            throw new IllegalStateException("There is no open render pass to finish");
        }
        this.inPass = false;
        this.out.put(Commands.END_PASS);
    }

    private static long tex(GpuTexture t) {
        return ((RustyTexture) t).handle;
    }

    private long use(GpuBuffer b) {
        RustyBuffer r = (RustyBuffer) b;
        r.lastUse = this.current;
        return r.handle;
    }

    @Override
    public void clearColorTexture(GpuTexture texture, Vector4fc c) {
        this.out.put(Commands.CLEAR_COLOR, tex(texture), Commands.pair(c.x(), c.y()), Commands.pair(c.z(), c.w()));
    }

    @Override
    public void clearDepthTexture(GpuTexture texture, double depth) {
        this.out.put(Commands.CLEAR_DEPTH, tex(texture), Double.doubleToRawLongBits(depth));
    }

    @Override
    public void clearColorAndDepthTextures(GpuTexture color, Vector4fc c, GpuTexture depth, double z) {
        this.clearColorTexture(color, c);
        this.clearDepthTexture(depth, z);
    }

    @Override
    public void clearColorAndDepthTextures(GpuTexture color, Vector4fc c, GpuTexture depth, double z, int x, int y, int w, int h) {
        this.out.put(Commands.CLEAR_REGION, tex(color), Commands.pair(c.x(), c.y()), Commands.pair(c.z(), c.w()));
        this.out.put(tex(depth), Double.doubleToRawLongBits(z), x, y, w, h);
    }

    @Override
    public void writeToBuffer(GpuBufferSlice to, ByteBuffer data) {
        RustyBuffer b = (RustyBuffer) to.buffer();
        int n = data.remaining();
        if (this.isDone(b.lastUse)) {
            // Nothing the GPU still has to run reads this, so write straight into it and skip the copy.
            MemoryUtil.memCopy(MemoryUtil.memAddress(data), b.contents + to.offset(), n);
            b.wrote(to.offset(), n);
            return;
        }
        // Only the previous frame still reads it: this copy can go ahead of everything in this one,
        // instead of cutting a render pass in two.
        long copy = b.lastUse < this.current ? Commands.COPY_EARLY : Commands.COPY_BB;
        GpuBufferSlice from = this.memory.uploadStaging(data, 16L, GpuBuffer.USAGE_COPY_SRC);
        this.out.put(copy, this.use(from.buffer()), from.offset(), this.use(b), to.offset(), n);
    }

    @Override
    public void copyToBuffer(GpuBufferSlice from, GpuBufferSlice to) {
        this.out.put(Commands.COPY_BB, this.use(from.buffer()), from.offset(), this.use(to.buffer()), to.offset(), from.length());
    }

    private void toTexture(GpuBufferSlice from, long skip, long row, GpuTexture to, int mip, int layer, int x, int y, int w, int h) {
        this.out.put(Commands.COPY_BT, this.use(from.buffer()), from.offset() + skip, row, tex(to), mip);
        this.out.put(layer, x, y, w, h);
    }

    @Override
    public void writeToTexture(GpuTexture to, ByteBuffer data, int mip, int layer, int x, int y, int w, int h) {
        GpuBufferSlice from = this.memory.uploadStaging(data, 16L, GpuBuffer.USAGE_COPY_SRC);
        this.toTexture(from, 0, (long) w * to.getFormat().blockSize(), to, mip, layer, x, y, w, h);
    }

    @Override
    public void copyBufferToTexture(GpuBufferSlice from, int sx, int sy, int sw, int sh, GpuTexture to, int dx, int dy, int w, int h, int mip, int layer) {
        long texel = to.getFormat().blockSize();
        this.toTexture(from, (sx + (long) sy * sw) * texel, sw * texel, to, mip, layer, dx, dy, w, h);
    }

    @Override
    public void copyTextureToBuffer(GpuTexture from, GpuBuffer to, long offset, Runnable callback, int mip) {
        this.copyTextureToBuffer(from, to, offset, callback, mip, 0, 0, from.getWidth(mip), from.getHeight(mip));
    }

    @Override
    public void copyTextureToBuffer(GpuTexture from, GpuBuffer to, long offset, Runnable callback, int mip, int x, int y, int w, int h) {
        this.out.put(Commands.COPY_TB, tex(from), mip, x, y, w);
        this.out.put(h, this.use(to), offset, (long) w * from.getFormat().blockSize());
        this.callbacks.add(new Callback(this.current, callback));
    }

    @Override
    public void copyTextureToTexture(GpuTexture from, GpuTexture to, int mip, int dx, int dy, int sx, int sy, int w, int h) {
        this.out.put(Commands.COPY_TT, tex(from), tex(to), mip, sx, sy);
        this.out.put(dx, dy, w, h);
    }

    void present(long surface, GpuTextureView view) {
        this.out.put(Commands.PRESENT, surface, ((RustyTexture.View) view).handle, view.getWidth(0), view.getHeight(0));
    }

    @Override
    public GpuFence createFence() {
        long submit = this.current;
        return new GpuFence() {
            private boolean done;

            @Override
            public boolean awaitCompletion(long timeoutMs) {
                return this.done = this.done || RustyEncoder.this.await(submit, timeoutMs * 1_000_000L);
            }

            @Override
            public void close() {
                this.done = true;
            }
        };
    }

    @Override
    public void writeTimestamp(GpuQueryPool pool, int index) {
        this.out.put(Commands.TIMESTAMP, ((RustyQueryPool) pool).handle, index);
    }
}
