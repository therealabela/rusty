package dev.abel.rusty;

import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemoryLayout;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;

/** The doors into librusty.dylib. Every pointer crosses as a plain long. */
final class Native {
    private static final ValueLayout.OfLong J = ValueLayout.JAVA_LONG;
    private static final ValueLayout.OfInt I = ValueLayout.JAVA_INT;
    private static final ValueLayout.OfFloat F = ValueLayout.JAVA_FLOAT;
    private static final Linker LINKER = Linker.nativeLinker();
    private static final SymbolLookup LIB = load();

    private static final MethodHandle INIT = fn("rusty_init", J);
    private static final MethodHandle SHUTDOWN = fn("rusty_shutdown", null, J);
    private static final MethodHandle DEVICE_NAME = fn("rusty_device_name", J, J, J, J);
    private static final MethodHandle NEXT_ERROR = fn("rusty_next_error", J, J, J, J);
    private static final MethodHandle BUFFER = fn("rusty_buffer", J, J, J, J);
    private static final MethodHandle TEXTURE = fn("rusty_texture", J, J, I, I, I, I, I, I, I);
    private static final MethodHandle VIEW = fn("rusty_view", J, J, I, I, I);
    private static final MethodHandle RETAIN = fn("rusty_retain", null, J);
    private static final MethodHandle SAMPLER = fn("rusty_sampler", J, J, I, I, I, I, I, F);
    private static final MethodHandle PIPELINE = fn("rusty_pipeline", J, J, J, J, J, J, J, J);
    private static final MethodHandle SURFACE = fn("rusty_surface", J, J, J);
    private static final MethodHandle SURFACE_CONFIGURE = fn("rusty_surface_configure", null, J, J, I, I, I);
    private static final MethodHandle SURFACE_FREE = fn("rusty_surface_free", null, J, J);
    private static final MethodHandle QUERY_POOL = fn("rusty_query_pool", J, I);
    private static final MethodHandle QUERY_GET = fn("rusty_query_get", J, J, I);
    private static final MethodHandle SET = fn("rusty_set", null, J, I, I);
    private static final MethodHandle SMOOTH_FLOATS = fn("rusty_smooth_floats", I, J);
    private static final MethodHandle NOW = fn("rusty_now", J);
    private static final MethodHandle SUBMIT = fn("rusty_submit", J, J, J, J);
    private static final MethodHandle WAIT = fn("rusty_wait", I, J, J, J);
    private static final MethodHandle STATS = fn("rusty_stats", null, J, J);

    private Native() {
    }

    private static SymbolLookup load() {
        String override = System.getProperty("rusty.lib");
        try {
            Path lib;
            if (override != null) {
                lib = Path.of(override);
            } else {
                lib = Files.createTempFile("librusty", ".dylib");
                lib.toFile().deleteOnExit();
                try (InputStream in = Native.class.getResourceAsStream("/natives/librusty.dylib")) {
                    if (in == null) {
                        throw new IOException("librusty.dylib is missing from the mod jar");
                    }
                    Files.copy(in, lib, StandardCopyOption.REPLACE_EXISTING);
                }
            }
            return SymbolLookup.libraryLookup(lib, Arena.global());
        } catch (IOException e) {
            throw new IllegalStateException("Could not load Rusty's engine", e);
        }
    }

    private static MethodHandle fn(String name, MemoryLayout result, MemoryLayout... args) {
        MemorySegment at = LIB.find(name).orElseThrow(() -> new IllegalStateException("Missing " + name));
        FunctionDescriptor d = result == null ? FunctionDescriptor.ofVoid(args) : FunctionDescriptor.of(result, args);
        return LINKER.downcallHandle(at, d);
    }

    private static RuntimeException oops(Throwable t) {
        return t instanceof RuntimeException r ? r : new IllegalStateException(t);
    }

    static long init() {
        try { return (long) INIT.invokeExact(); } catch (Throwable t) { throw oops(t); }
    }

    static void shutdown(long e) {
        try { SHUTDOWN.invokeExact(e); } catch (Throwable t) { throw oops(t); }
    }

    private static String text(MethodHandle h, long e) {
        try (Arena a = Arena.ofConfined()) {
            MemorySegment out = a.allocate(8192);
            long n = (long) h.invokeExact(e, out.address(), 8192L);
            return n == 0 ? null : new String(out.asSlice(0, n).toArray(ValueLayout.JAVA_BYTE), StandardCharsets.UTF_8);
        } catch (Throwable t) { throw oops(t); }
    }

    static String deviceName(long e) {
        return text(DEVICE_NAME, e);
    }

    /** The next unreported problem, or null. */
    static String nextError(long e) {
        return text(NEXT_ERROR, e);
    }

    static long buffer(long e, long size, long contentsOut) {
        try { return (long) BUFFER.invokeExact(e, size, contentsOut); } catch (Throwable t) { throw oops(t); }
    }

    static long texture(long e, int format, int w, int h, int layers, int mips, boolean cube, boolean attach) {
        try { return (long) TEXTURE.invokeExact(e, format, w, h, layers, mips, cube ? 1 : 0, attach ? 1 : 0); } catch (Throwable t) { throw oops(t); }
    }

    static boolean smoothFloats(long e) {
        try { return (int) SMOOTH_FLOATS.invokeExact(e) != 0; } catch (Throwable t) { throw oops(t); }
    }

    /** Kind 0 is a plain view, 1 a cube, and 2 has the red channel in all four. */
    static long view(long texture, int base, int mips, int kind) {
        try { return (long) VIEW.invokeExact(texture, base, mips, kind); } catch (Throwable t) { throw oops(t); }
    }

    static void retain(long o) {
        try { RETAIN.invokeExact(o); } catch (Throwable t) { throw oops(t); }
    }

    static long sampler(long e, int u, int v, int min, int mag, int aniso, float maxLod) {
        try { return (long) SAMPLER.invokeExact(e, u, v, min, mag, aniso, maxLod); } catch (Throwable t) { throw oops(t); }
    }

    static long pipeline(long e, long[] words, String vs, String fs) {
        try (Arena a = Arena.ofConfined()) {
            MemorySegment w = a.allocateFrom(J, words);
            byte[] v = vs.getBytes(StandardCharsets.UTF_8);
            byte[] f = fs.getBytes(StandardCharsets.UTF_8);
            MemorySegment vm = a.allocateFrom(ValueLayout.JAVA_BYTE, v);
            MemorySegment fm = a.allocateFrom(ValueLayout.JAVA_BYTE, f);
            return (long) PIPELINE.invokeExact(e, w.address(), (long) words.length, vm.address(), (long) v.length, fm.address(), (long) f.length);
        } catch (Throwable t) { throw oops(t); }
    }

    static long surface(long e, long nsWindow) {
        try { return (long) SURFACE.invokeExact(e, nsWindow); } catch (Throwable t) { throw oops(t); }
    }

    static void surfaceConfigure(long e, long s, int w, int h, boolean vsync) {
        try { SURFACE_CONFIGURE.invokeExact(e, s, w, h, vsync ? 1 : 0); } catch (Throwable t) { throw oops(t); }
    }

    static void surfaceFree(long e, long s) {
        try { SURFACE_FREE.invokeExact(e, s); } catch (Throwable t) { throw oops(t); }
    }

    static long queryPool(int n) {
        try { return (long) QUERY_POOL.invokeExact(n); } catch (Throwable t) { throw oops(t); }
    }

    static long queryGet(long p, int i) {
        try { return (long) QUERY_GET.invokeExact(p, i); } catch (Throwable t) { throw oops(t); }
    }

    static void set(long e, int part, boolean on) {
        try {
            SET.invokeExact(e, part, on ? 1 : 0);
        } catch (Throwable t) {
            throw oops(t);
        }
    }

    static long now() {
        try { return (long) NOW.invokeExact(); } catch (Throwable t) { throw oops(t); }
    }

    static long submit(long e, long words, long n) {
        try { return (long) SUBMIT.invokeExact(e, words, n); } catch (Throwable t) { throw oops(t); }
    }

    static boolean await(long e, long index, long timeoutNs) {
        try { return (int) WAIT.invokeExact(e, index, timeoutNs) != 0; } catch (Throwable t) { throw oops(t); }
    }

    static void stats(long e, long out) {
        try { STATS.invokeExact(e, out); } catch (Throwable t) { throw oops(t); }
    }
}
