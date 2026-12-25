package dev.abel.rusty;

import com.mojang.blaze3d.GpuFormat;
import com.mojang.blaze3d.buffers.GpuBuffer;
import com.mojang.blaze3d.pipeline.CompiledRenderPipeline;
import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.preprocessor.GlslPreprocessor;
import com.mojang.blaze3d.shaders.ShaderSource;
import com.mojang.blaze3d.shaders.ShaderType;
import com.mojang.blaze3d.systems.CommandEncoderBackend;
import com.mojang.blaze3d.systems.DeviceFeatures;
import com.mojang.blaze3d.systems.DeviceInfo;
import com.mojang.blaze3d.systems.DeviceLimits;
import com.mojang.blaze3d.systems.DeviceType;
import com.mojang.blaze3d.systems.GpuDeviceBackend;
import com.mojang.blaze3d.systems.GpuQueryPool;
import com.mojang.blaze3d.systems.GpuSurfaceBackend;
import com.mojang.blaze3d.systems.HintsAndWorkarounds;
import com.mojang.blaze3d.textures.AddressMode;
import com.mojang.blaze3d.textures.FilterMode;
import com.mojang.blaze3d.textures.GpuSampler;
import com.mojang.blaze3d.textures.GpuTexture;
import com.mojang.blaze3d.textures.GpuTextureView;
import com.mojang.logging.LogUtils;
import dev.abel.rusty.settings.Settings;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.OptionalDouble;
import java.util.Set;
import java.util.function.Supplier;
import net.minecraft.client.renderer.ShaderDefines;
import net.minecraft.resources.Identifier;
import org.lwjgl.system.MemoryStack;
import org.lwjgl.system.MemoryUtil;
import org.slf4j.Logger;

public class RustyDevice implements GpuDeviceBackend {
    private static final Logger LOGGER = LogUtils.getLogger();
    /** -Drusty.dump=folder writes out every translated shader. */
    /** -Drusty.slow=true tells about every shader that was not ready in time. */
    private static final boolean SLOW = Boolean.getBoolean("rusty.slow");
    private static final String DUMP = System.getProperty("rusty.dump");
    private static volatile RustyDevice active;

    private record Key(Identifier id, ShaderType type, ShaderDefines defines) {
    }

    private final long engine;
    private final ShaderSource source;
    private final Shaders shaders = new Shaders();
    private final Map<RenderPipeline, RustyPipeline> pipelines = new IdentityHashMap<>();
    private final Map<Key, ByteBuffer> spirv = new HashMap<>();
    private final RustyEncoder encoder;
    private volatile boolean closing;
    /** Held for reading while something is built off the main thread, so the engine cannot go away under it. */
    private final java.util.concurrent.locks.ReadWriteLock busy = new java.util.concurrent.locks.ReentrantReadWriteLock();
    /** Built ahead of time, but never used. The main thread lets go of them. */
    private final java.util.Queue<RustyPipeline> unused = new java.util.concurrent.ConcurrentLinkedQueue<>();
    private long shadowSampler;
    private final DeviceInfo info;

    protected RustyDevice(long engine, ShaderSource source) {
        this.engine = engine;
        this.source = source;
        this.encoder = Packs.current().encoder(this, engine);
        this.info = new DeviceInfo(
            Native.deviceName(engine), "Apple", "Rusty " + RustyBackend.VERSION + " on Metal", true, "Rusty", 1.0F,
            new DeviceLimits(16, 16, 16384, 1L << 32, Integer.MAX_VALUE, 8),
            new DeviceFeatures(true, true, false, true, true, true, true),
            Set.of(), new HintsAndWorkarounds(false, false), DeviceType.INTEGRATED);
        active = this;
        Settings.attach((part, on) -> Native.set(engine, part.ordinal(), on));
    }

    public static boolean running() {
        return active != null;
    }

    /** Null when the game runs on something else. */
    public static RustyDevice current() {
        return active;
    }

    /** passes, merged passes, folded clears, copy batches, draws, then nanoseconds: GPU, encoding, waiting, then whether it was shown. Null when Rusty is not running. */
    public static long[] stats() {
        if (active == null) {
            return null;
        }
        try (MemoryStack stack = MemoryStack.stackPush()) {
            long out = stack.nmalloc(8, 72);
            Native.stats(active.engine, out);
            long[] v = new long[9];
            for (int i = 0; i < 9; i++) {
                v[i] = MemoryUtil.memGetLong(out + i * 8L);
            }
            return v;
        }
    }

    @Override
    public GpuSurfaceBackend createSurface(long window) {
        return new RustySurface(this.engine, window);
    }

    @Override
    public CommandEncoderBackend createCommandEncoder() {
        return this.encoder;
    }

    @Override
    public GpuSampler createSampler(AddressMode u, AddressMode v, FilterMode min, FilterMode mag, int anisotropy, OptionalDouble maxLod) {
        return new RustySampler(this.encoder, this.engine, u, v, min, mag, anisotropy, maxLod);
    }

    @Override
    public GpuTexture createTexture(Supplier<String> label, int usage, GpuFormat format, int width, int height, int layers, int mips) {
        return this.createTexture(label == null ? "" : label.get(), usage, format, width, height, layers, mips);
    }

    @Override
    public GpuTexture createTexture(String label, int usage, GpuFormat format, int width, int height, int layers, int mips) {
        return new RustyTexture(this.encoder, this.engine, usage, label == null ? "" : label, format, width, height, layers, mips);
    }

    @Override
    public GpuTextureView createTextureView(GpuTexture texture) {
        return this.createTextureView(texture, 0, texture.getMipLevels());
    }

    @Override
    public GpuTextureView createTextureView(GpuTexture texture, int base, int mips) {
        return new RustyTexture.View(this.encoder, (RustyTexture) texture, base, mips);
    }

    @Override
    public GpuBuffer createBuffer(Supplier<String> label, int usage, long size) {
        try (MemoryStack stack = MemoryStack.stackPush()) {
            long out = stack.nmalloc(8, 8);
            long handle = Native.buffer(this.engine, size, out);
            if (handle == 0) {
                throw new OutOfMemoryError("Metal could not allocate " + size + " bytes for " + (label == null ? "a buffer" : label.get()));
            }
            return new RustyBuffer(this.encoder, usage, size, handle, MemoryUtil.memGetLong(out));
        }
    }

    @Override
    public GpuBuffer createBuffer(Supplier<String> label, int usage, ByteBuffer data) {
        Packs.current().beforeCopy();
        GpuBuffer b = this.createBuffer(label, usage | GpuBuffer.USAGE_COPY_DST, (long) data.remaining());
        this.encoder.writeToBuffer(b.slice(), data);
        return b;
    }

    @Override
    public List<String> getLastDebugMessages() {
        return List.of();
    }

    @Override
    public boolean isDebuggingEnabled() {
        return false;
    }

    /** Compares depth instead of reading it. */
    long shadowSampler() {
        if (this.shadowSampler == 0) {
            this.shadowSampler = Native.sampler(this.engine, 100, 100, 1, 1, 1, 0.0F);
        }
        return this.shadowSampler;
    }

    RustyPipeline pipeline(RenderPipeline p) {
        RustyPipeline known = this.pipelines.get(p);
        return known != null ? known : this.compile(p, this.source);
    }

    @Override
    public CompiledRenderPipeline precompilePipeline(RenderPipeline p, ShaderSource custom) {
        RustyPipeline known = this.pipelines.get(p);
        return known != null ? known : this.compile(p, custom == null ? this.source : custom);
    }

    private ByteBuffer shader(Identifier id, ShaderType type, ShaderDefines defines, ShaderSource source) throws Shaders.Failure {
        Key key = new Key(id, type, defines);
        ByteBuffer known = this.spirv.get(key);
        if (known == null) {
            known = this.spirv(id, type, defines, source);
            this.spirv.put(key, known);
        }
        return known;
    }

    private ByteBuffer spirv(Identifier id, ShaderType type, ShaderDefines defines, ShaderSource source) throws Shaders.Failure {
        String text = source.get(id, type);
        if (text == null) {
            throw new Shaders.Failure("nobody gave the text of " + type + " shader " + id);
        }
        return this.shaders.toSpirv(id.toDebugFileName(), GlslPreprocessor.injectDefines(text, defines), type);
    }

    private RustyPipeline compile(RenderPipeline p, ShaderSource source) {
        RustyPipeline made = RustyPipeline.INVALID;
        long began = System.nanoTime();
        try {
            ByteBuffer v = this.shader(p.getVertexShader(), ShaderType.VERTEX, p.getShaderDefines(), source);
            ByteBuffer f = this.shader(p.getFragmentShader(), ShaderType.FRAGMENT, p.getShaderDefines(), source);
            made = this.build(p, v, f);
            if (!made.isValid()) {
                this.encoder.complain();
            }
        } catch (Shaders.Failure | java.io.IOException e) {
            LOGGER.error("[Rusty] Could not build pipeline {}: {}", p.getLocation(), e.getMessage());
        }
        this.pipelines.put(p, made);
        if (SLOW) {
            LOGGER.info("[Rusty] frame held up {} ms by building {}", (System.nanoTime() - began) / 1000 / 1000.0, p.getLocation());
        }
        return made;
    }

    private RustyPipeline build(RenderPipeline p, ByteBuffer v, ByteBuffer f) throws Shaders.Failure, java.io.IOException {
        Shaders.Linked linked = this.shaders.link(p, v, f);
        if (DUMP != null) {
            Path to = Path.of(DUMP, p.getLocation().toDebugFileName());
            Files.createDirectories(to.getParent());
            Files.writeString(Path.of(to + ".vert.metal"), linked.vertex());
            Files.writeString(Path.of(to + ".frag.metal"), linked.fragment());
        }
        long handle = Native.pipeline(this.engine, RustyPipeline.describe(p, linked.attributes()), linked.vertex(), linked.fragment());
        if (handle == 0) {
            LOGGER.error("[Rusty] Metal refused pipeline {}", p.getLocation());
            return RustyPipeline.INVALID;
        }
        return new RustyPipeline(handle, linked.bindings());
    }

    /** Builds a pipeline on any thread, before it is needed. Null if that did not work out. */
    public CompiledRenderPipeline ahead(RenderPipeline p, ShaderSource source) {
        this.busy.readLock().lock();
        ByteBuffer v = null, f = null;
        try {
            if (this.closing) {
                return null;
            }
            v = this.spirv(p.getVertexShader(), ShaderType.VERTEX, p.getShaderDefines(), source);
            f = this.spirv(p.getFragmentShader(), ShaderType.FRAGMENT, p.getShaderDefines(), source);
            RustyPipeline made = this.build(p, v, f);
            return made.isValid() ? made : null;
        } catch (Shaders.Failure | java.io.IOException e) {
            LOGGER.warn("[Rusty] Could not build pipeline {} ahead of time: {}", p.getLocation(), e.getMessage());
            return null;
        } finally {
            MemoryUtil.memFree(v);
            MemoryUtil.memFree(f);
            this.busy.readLock().unlock();
        }
    }

    /** Main thread only. False if there already is one. */
    public boolean adopt(RenderPipeline p, CompiledRenderPipeline made) {
        return this.pipelines.putIfAbsent(p, (RustyPipeline) made) == null;
    }

    public void scrap(CompiledRenderPipeline made) {
        this.unused.add((RustyPipeline) made);
    }

    @Override
    public void clearPipelineCache() {
        this.drop(p -> this.closing || !Packs.current().keep(p));
        this.spirv.values().forEach(MemoryUtil::memFree);
        this.spirv.clear();
    }

    /** Lets go of some pipelines and tells which. They are built again if they turn out to be needed. */
    protected List<RenderPipeline> drop(java.util.function.Predicate<RenderPipeline> which) {
        for (RustyPipeline p = this.unused.poll(); p != null; p = this.unused.poll()) {
            this.encoder.out.put(Commands.FREE_PIPELINE, p.handle);
        }
        List<RenderPipeline> gone = new java.util.ArrayList<>();
        this.pipelines.entrySet().removeIf(e -> {
            if (!which.test(e.getKey())) {
                return false;
            }
            if (e.getValue().isValid()) {
                this.encoder.out.put(Commands.FREE_PIPELINE, e.getValue().handle);
            }
            return gone.add(e.getKey());
        });
        return gone;
    }

    @Override
    public void close() {
        this.closing = true;
        // Wait for whatever is being built right now.
        this.busy.writeLock().lock();
        try {
            this.clearPipelineCache();
            this.encoder.finish();
            this.shaders.close();
            active = null;
            Native.shutdown(this.engine);
        } finally {
            this.busy.writeLock().unlock();
        }
    }

    @Override
    public GpuQueryPool createTimestampQueryPool(int size) {
        return new RustyQueryPool(size);
    }

    @Override
    public long getTimestampNow() {
        return Native.now();
    }

    @Override
    public DeviceInfo getDeviceInfo() {
        return this.info;
    }
}
