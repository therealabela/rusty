package dev.abel.rusty;

import com.mojang.blaze3d.GpuFormat;
import com.mojang.blaze3d.textures.GpuTexture;
import com.mojang.blaze3d.textures.GpuTextureView;
import com.mojang.blaze3d.vulkan.VulkanConst;

public final class RustyTexture extends GpuTexture {
    final long handle;
    private final RustyEncoder encoder;
    private boolean closed;

    RustyTexture(RustyEncoder encoder, long engine, int usage, String label, GpuFormat format, int width, int height, int layers, int mips) {
        super(usage, label, format, width, height, layers, mips);
        this.encoder = encoder;
        this.handle = Native.texture(engine, VulkanConst.toVk(format), width, height, layers, mips, this.isCube(), (usage & USAGE_RENDER_ATTACHMENT) != 0);
        if (this.handle == 0) {
            throw new IllegalStateException("Could not make texture " + label + ": " + Native.nextError(engine));
        }
    }

    boolean isCube() {
        return (this.usage() & USAGE_CUBEMAP_COMPATIBLE) != 0;
    }

    @Override
    public void close() {
        if (!this.closed) {
            this.closed = true;
            // Views hold their own reference, so this is safe even if one is still open.
            this.encoder.release(this.handle);
        }
    }

    @Override
    public boolean isClosed() {
        return this.closed;
    }

    static final class View extends GpuTextureView {
        final long handle;
        private final RustyEncoder encoder;
        private boolean closed;

        View(RustyEncoder encoder, RustyTexture texture, int base, int mips) {
            super(texture, base, mips);
            this.encoder = encoder;
            boolean red = Packs.current().redOnly();
            boolean whole = !red && base == 0 && mips == texture.getMipLevels() && (texture.isCube() || texture.getDepthOrLayers() == 1);
            if (whole) {
                Native.retain(texture.handle);
                this.handle = texture.handle;
            } else {
                this.handle = Native.view(texture.handle, base, mips, red ? 2 : texture.isCube() ? 1 : 0);
            }
        }

        @Override
        public void close() {
            if (!this.closed) {
                this.closed = true;
                this.encoder.release(this.handle);
            }
        }

        @Override
        public boolean isClosed() {
            return this.closed;
        }
    }
}
