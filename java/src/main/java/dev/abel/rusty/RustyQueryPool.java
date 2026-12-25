package dev.abel.rusty;

import com.mojang.blaze3d.systems.GpuQueryPool;
import java.util.OptionalLong;

final class RustyQueryPool implements GpuQueryPool {
    final long handle;
    private final int size;

    RustyQueryPool(int size) {
        this.size = size;
        this.handle = Native.queryPool(size);
    }

    @Override
    public int size() {
        return this.size;
    }

    @Override
    public OptionalLong getValue(int index) {
        long v = Native.queryGet(this.handle, index);
        return v < 0 ? OptionalLong.empty() : OptionalLong.of(v);
    }

    @Override
    public OptionalLong[] getValues(int index, int count) {
        if (index < 0 || index + count > this.size) {
            throw new IndexOutOfBoundsException(count + " values from " + index + " do not fit a pool of " + this.size);
        }
        OptionalLong[] out = new OptionalLong[count];
        for (int i = 0; i < count; i++) {
            out[i] = this.getValue(index + i);
        }
        return out;
    }

    @Override
    public void close() {
        // Left alone on purpose: a frame still on the GPU may write to it, and it is only a few bytes.
    }
}
