package dev.abel.rusty;

import com.mojang.blaze3d.buffers.GpuBufferSlice;
import com.mojang.blaze3d.systems.TransientMemory;
import java.nio.ByteBuffer;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import org.lwjgl.system.MemoryStack;
import org.lwjgl.system.MemoryUtil;

/**
 * Scratch memory for one frame. The other backends keep a CPU copy and a GPU copy and copy between them.
 * Here both are the same memory, so data is written once and the GPU reads it where it lies.
 */
final class RustyMemory implements TransientMemory {
    private static final long BLOCK = 1 << 20;
    private static final int KEEP = 32;

    private record Block(long handle, long contents, long size) {
    }

    private record Retired(long submit, List<Block> blocks) {
    }

    private final long engine;
    private final RustyEncoder encoder;
    private final ArrayDeque<Block> free = new ArrayDeque<>();
    private final ArrayDeque<Retired> retired = new ArrayDeque<>();
    private List<Block> used = new ArrayList<>();
    private Block block;
    private long at;

    private final List<long[]> cpu = new ArrayList<>();
    private int cpuBlock;
    private long cpuAt;

    RustyMemory(long engine, RustyEncoder encoder) {
        this.engine = engine;
        this.encoder = encoder;
    }

    private static long up(long v, long to) {
        long r = v % to;
        return r == 0 ? v : v + to - r;
    }

    private Block grab(long size) {
        if (size <= BLOCK && !this.free.isEmpty()) {
            return this.free.pop();
        }
        long cap = Math.max(size, BLOCK);
        try (MemoryStack stack = MemoryStack.stackPush()) {
            long out = stack.nmalloc(8, 8);
            long handle = Native.buffer(this.engine, cap, out);
            if (handle == 0) {
                throw new OutOfMemoryError("Metal could not allocate " + cap + " bytes");
            }
            return new Block(handle, MemoryUtil.memGetLong(out), cap);
        }
    }

    private GpuBufferSlice.MappedView take(long size, long alignment, int usage) {
        // Keep odd alignments (some callers align to the vertex size), but never go below 16.
        long align = 16 % alignment == 0 ? 16 : alignment;
        long start = this.block == null ? 0 : up(this.at, align);
        Block b = this.block;
        if (b == null || start + size > b.size) {
            b = this.grab(size);
            this.used.add(b);
            start = 0;
            // A one-off giant block should not replace a normal one that still has room.
            if (this.block == null || b.size == BLOCK) {
                this.block = b;
                this.at = size;
            }
        } else {
            this.at = start + size;
        }
        RustyBuffer.Transient buffer = new RustyBuffer.Transient(this.encoder, usage, b.size, b.handle, b.contents);
        return new GpuBufferSlice.MappedView(new GpuBufferSlice(buffer, start, size), MemoryUtil.memByteBuffer(b.contents + start, (int) size), () -> {});
    }

    void endSubmit(long submit) {
        this.retired.add(new Retired(submit, this.used));
        this.used = new ArrayList<>();
        this.block = null;
        this.cpuBlock = 0;
        this.cpuAt = 0;
    }

    void completed(long submit) {
        while (!this.retired.isEmpty() && this.retired.peek().submit <= submit) {
            for (Block b : this.retired.pop().blocks) {
                if (b.size == BLOCK && this.free.size() < KEEP) {
                    this.free.push(b);
                } else {
                    this.encoder.release(b.handle);
                }
            }
        }
    }

    @Override
    public ByteBuffer allocateCpu(long size, long alignment, long minimum, long elementSize) {
        long start = up(this.cpuAt, Math.max(alignment, 16));
        while (true) {
            if (this.cpuBlock == this.cpu.size()) {
                long cap = Math.max(size, BLOCK);
                this.cpu.add(new long[]{MemoryUtil.nmemAllocChecked(cap), cap});
            }
            long[] b = this.cpu.get(this.cpuBlock);
            if (start + size <= b[1]) {
                this.cpuAt = start + size;
                return MemoryUtil.memByteBuffer(b[0] + start, (int) size);
            }
            this.cpuBlock++;
            start = 0;
        }
    }

    @Override
    public GpuBufferSlice.MappedView allocateStaging(long size, long alignment, int usage, long minimum, long elementSize) {
        return this.take(size, alignment, usage);
    }

    @Override
    public GpuBufferSlice allocateGpu(long size, long alignment, int usage, long minimum, long elementSize) {
        return this.take(size, alignment, usage).slice();
    }

    @Override
    public GpuBufferSlice.MappedView allocateGpuMapped(long size, long alignment, int usage, long minimum, long elementSize) {
        return this.take(size, alignment, usage);
    }

    private GpuBufferSlice upload(List<ByteBuffer> data, long alignment, int usage) {
        long total = 0;
        for (ByteBuffer b : data) {
            total = up(total + b.remaining(), alignment);
        }
        GpuBufferSlice.MappedView view = this.take(total, alignment, usage);
        long out = MemoryUtil.memAddress(view.data());
        long offset = 0;
        for (ByteBuffer b : data) {
            MemoryUtil.memCopy(MemoryUtil.memAddress(b), out + offset, b.remaining());
            offset = up(offset + b.remaining(), alignment);
        }
        return view.slice();
    }

    private List<GpuBufferSlice> uploadEach(List<ByteBuffer> data, long alignment, int usage) {
        List<GpuBufferSlice> out = new ArrayList<>(data.size());
        for (ByteBuffer b : data) {
            out.add(this.upload(List.of(b), alignment, usage));
        }
        return out;
    }

    @Override
    public GpuBufferSlice uploadStaging(List<ByteBuffer> data, long alignment, int usage, long minimum, long elementSize) {
        return this.upload(data, alignment, usage);
    }

    @Override
    public GpuBufferSlice uploadGpu(List<ByteBuffer> data, long alignment, int usage, long minimum, long elementSize) {
        return this.upload(data, alignment, usage);
    }

    @Override
    public List<GpuBufferSlice> multiUploadStaging(List<ByteBuffer> data, long alignment, int usage) {
        return this.uploadEach(data, alignment, usage);
    }

    @Override
    public List<GpuBufferSlice> multiUploadGpu(List<ByteBuffer> data, long alignment, int usage) {
        return this.uploadEach(data, alignment, usage);
    }
}
