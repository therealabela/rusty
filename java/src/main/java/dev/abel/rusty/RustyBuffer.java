package dev.abel.rusty;

import com.mojang.blaze3d.buffers.GpuBuffer;
import com.mojang.blaze3d.buffers.GpuBufferSlice;
import org.lwjgl.system.MemoryUtil;

/** A Metal buffer. The Mac's CPU and GPU share memory, so mapping one is just handing out its address. */
public class RustyBuffer extends GpuBuffer {
    final long handle;
    final long contents;
    /** The last submit that used this buffer, so writes know when they can skip the GPU copy. */
    long lastUse;
    private final RustyEncoder encoder;
    private boolean closed;

    RustyBuffer(RustyEncoder encoder, int usage, long size, long handle, long contents) {
        super(usage, size);
        this.encoder = encoder;
        this.handle = handle;
        this.contents = contents;
    }

    @Override
    public boolean isClosed() {
        return this.closed;
    }

    @Override
    public void close() {
        if (!this.closed) {
            this.closed = true;
            this.encoder.release(this.handle);
        }
    }

    @Override
    public GpuBufferSlice.MappedView map(long offset, long length, boolean read, boolean write) {
        if (this.isClosed()) {
            throw new IllegalStateException("This buffer was closed before");
        }
        if (!read && !write) {
            throw new IllegalArgumentException("Mapping a buffer needs read, write or both");
        }
        if (read && (this.usage() & USAGE_MAP_READ) == 0) {
            throw new IllegalStateException("This buffer was not made for reading");
        }
        if (write && (this.usage() & USAGE_MAP_WRITE) == 0) {
            throw new IllegalStateException("This buffer was not made for writing");
        }
        if (offset < 0 || length < 0 || offset + length > this.size() || length > Integer.MAX_VALUE) {
            throw new IllegalArgumentException("Cannot map " + length + " bytes at " + offset + " of a " + this.size() + " byte buffer");
        }
        return new GpuBufferSlice.MappedView(this.slice(offset, length), MemoryUtil.memByteBuffer(this.contents + offset, (int) length), () -> {
            if (write) {
                this.wrote(offset, length);
            }
        });
    }

    /** Tells the engine that vertices changed without a copy command it could see. */
    void wrote(long offset, long length) {
        if ((this.usage() & USAGE_VERTEX) != 0 && !this.closed) {
            this.encoder.out.put(Commands.WROTE, this.handle, offset, length);
        }
    }

    /** Memory that only lives until the end of the current submit. */
    static final class Transient extends RustyBuffer {
        private final RustyEncoder owner;
        private final long born;

        Transient(RustyEncoder encoder, int usage, long size, long handle, long contents) {
            super(encoder, usage, size, handle, contents);
            this.owner = encoder;
            this.born = encoder.current();
        }

        @Override
        public boolean isClosed() {
            return this.born < this.owner.current();
        }

        @Override
        public void close() {
        }

        @Override
        public GpuBufferSlice.MappedView map(long offset, long length, boolean read, boolean write) {
            throw new IllegalStateException("A one-frame buffer has no mapping");
        }

        @Override
        public GpuBufferSlice slice(long offset, long length) {
            throw new IllegalStateException("A one-frame buffer cannot be cut up");
        }

        @Override
        public GpuBufferSlice slice() {
            throw new IllegalStateException("A one-frame buffer cannot be cut up");
        }
    }
}
