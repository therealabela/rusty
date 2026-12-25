package dev.abel.rusty;

import org.lwjgl.system.MemoryUtil;

/** One frame of commands as 64 bit words. The numbers match {@code encoder.rs}. */
final class Commands {
    static final long BEGIN_PASS = 1, END_PASS = 2, PIPELINE = 3, BUFFER = 4, TEXTURE = 5, TEXEL = 6, SCISSOR = 7, VERTEX = 8, INDEX = 9,
        DRAW_INDEXED = 10, DRAW = 11, MULTI_INDEXED = 12, MULTI = 13, INDEXED_INDIRECT = 14, INDIRECT = 15, PUSH = 16, VIEWPORT = 17,
        COPY_BB = 20, COPY_BT = 21, COPY_TB = 22, COPY_TT = 23, CLEAR_COLOR = 24, CLEAR_DEPTH = 25, CLEAR_REGION = 26, COPY_EARLY = 27, WROTE = 28, MIPMAPS = 29,
        RELEASE = 30, FREE_PIPELINE = 31, PRESENT = 32, TIMESTAMP = 33;

    private long base;
    private long at;
    private long end;
    /** The memory of the frame before, which the engine may still be reading. */
    private long otherBase;
    private long otherEnd;

    Commands() {
        long cap = 1 << 20;
        this.base = MemoryUtil.nmemAllocChecked(cap);
        this.at = this.base;
        this.end = this.base + cap;
        this.otherBase = MemoryUtil.nmemAllocChecked(cap);
        this.otherEnd = this.otherBase + cap;
    }

    /** Makes room for n more words. Everything below assumes this was called. */
    private long room(int n) {
        if (this.at + n * 8L > this.end) {
            long used = this.at - this.base;
            long cap = Math.max((this.end - this.base) * 2, used + n * 8L);
            this.base = MemoryUtil.nmemReallocChecked(this.base, cap);
            this.at = this.base + used;
            this.end = this.base + cap;
        }
        long p = this.at;
        this.at += n * 8L;
        return p;
    }

    void put(long a) {
        MemoryUtil.memPutLong(this.room(1), a);
    }

    void put(long a, long b) {
        long p = this.room(2);
        MemoryUtil.memPutLong(p, a);
        MemoryUtil.memPutLong(p + 8, b);
    }

    void put(long a, long b, long c) {
        long p = this.room(3);
        MemoryUtil.memPutLong(p, a);
        MemoryUtil.memPutLong(p + 8, b);
        MemoryUtil.memPutLong(p + 16, c);
    }

    void put(long a, long b, long c, long d) {
        long p = this.room(4);
        MemoryUtil.memPutLong(p, a);
        MemoryUtil.memPutLong(p + 8, b);
        MemoryUtil.memPutLong(p + 16, c);
        MemoryUtil.memPutLong(p + 24, d);
    }

    void put(long a, long b, long c, long d, long e) {
        this.put(a, b, c, d);
        this.put(e);
    }

    void put(long a, long b, long c, long d, long e, long f) {
        long p = this.room(6);
        MemoryUtil.memPutLong(p, a);
        MemoryUtil.memPutLong(p + 8, b);
        MemoryUtil.memPutLong(p + 16, c);
        MemoryUtil.memPutLong(p + 24, d);
        MemoryUtil.memPutLong(p + 32, e);
        MemoryUtil.memPutLong(p + 40, f);
    }

    /** Raw bytes, padded to a whole word. */
    void bytes(long src, int n) {
        int words = (n + 7) >> 3;
        if (words > 0) {
            MemoryUtil.memCopy(src, this.room(words), n);
        }
    }

    static long pair(float a, float b) {
        return Integer.toUnsignedLong(Float.floatToRawIntBits(a)) | (long) Float.floatToRawIntBits(b) << 32;
    }

    long address() {
        return this.base;
    }

    long words() {
        return (this.at - this.base) >> 3;
    }

    /** Starts the next frame in the other half of the memory. The frame before the last one must be finished. */
    void flip() {
        long b = this.base;
        long e = this.end;
        this.base = this.otherBase;
        this.end = this.otherEnd;
        this.otherBase = b;
        this.otherEnd = e;
        this.at = this.base;
    }

    void free() {
        MemoryUtil.nmemFree(this.base);
        MemoryUtil.nmemFree(this.otherBase);
    }
}
