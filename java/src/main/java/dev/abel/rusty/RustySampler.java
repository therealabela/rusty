package dev.abel.rusty;

import com.mojang.blaze3d.textures.AddressMode;
import com.mojang.blaze3d.textures.FilterMode;
import com.mojang.blaze3d.textures.GpuSampler;
import com.mojang.blaze3d.vulkan.VulkanConst;
import java.util.OptionalDouble;

final class RustySampler extends GpuSampler {
    final long handle;
    private final RustyEncoder encoder;
    private final AddressMode u;
    private final AddressMode v;
    private final FilterMode min;
    private final FilterMode mag;
    private final int anisotropy;
    private final OptionalDouble maxLod;
    private boolean closed;

    RustySampler(RustyEncoder encoder, long engine, AddressMode u, AddressMode v, FilterMode min, FilterMode mag, int anisotropy, OptionalDouble maxLod) {
        this.encoder = encoder;
        this.u = u;
        this.v = v;
        this.min = min;
        this.mag = mag;
        this.anisotropy = anisotropy;
        this.maxLod = maxLod;
        this.handle = Native.sampler(engine, VulkanConst.toVk(u), VulkanConst.toVk(v), VulkanConst.toVk(min), VulkanConst.toVk(mag), anisotropy, (float) maxLod.orElse(1000.0));
    }

    @Override
    public AddressMode getAddressModeU() {
        return this.u;
    }

    @Override
    public AddressMode getAddressModeV() {
        return this.v;
    }

    @Override
    public FilterMode getMinFilter() {
        return this.min;
    }

    @Override
    public FilterMode getMagFilter() {
        return this.mag;
    }

    @Override
    public int getMaxAnisotropy() {
        return this.anisotropy;
    }

    @Override
    public OptionalDouble getMaxLod() {
        return this.maxLod;
    }

    @Override
    public void close() {
        if (!this.closed) {
            this.closed = true;
            this.encoder.release(this.handle);
        }
    }
}
