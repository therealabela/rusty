package dev.abel.rusty;

import com.mojang.blaze3d.systems.CommandEncoderBackend;
import com.mojang.blaze3d.systems.GpuSurface;
import com.mojang.blaze3d.systems.GpuSurfaceBackend;
import com.mojang.blaze3d.textures.GpuTextureView;
import java.util.Collection;
import java.util.EnumSet;
import org.lwjgl.glfw.GLFWNativeCocoa;

final class RustySurface implements GpuSurfaceBackend {
    private final long engine;
    private final long handle;

    RustySurface(long engine, long window) {
        this.engine = engine;
        this.handle = Native.surface(engine, GLFWNativeCocoa.glfwGetCocoaWindow(window));
        if (this.handle == 0) {
            throw new IllegalStateException("Could not put a Metal layer in the window");
        }
    }

    @Override
    public void configure(GpuSurface.Configuration c) {
        Native.surfaceConfigure(this.engine, this.handle, c.width(), c.height(), c.presentMode() != GpuSurface.PresentMode.IMMEDIATE);
    }

    @Override
    public boolean isSuboptimal() {
        return false;
    }

    @Override
    public void acquireNextTexture() {
        // Rust picks up the screen at the very end of the frame instead.
    }

    @Override
    public void blitFromTexture(CommandEncoderBackend encoder, GpuTextureView view) {
        ((RustyEncoder) encoder).present(this.handle, view);
    }

    @Override
    public void present() {
        // Already part of the submitted frame.
    }

    @Override
    public void close() {
        Native.surfaceFree(this.engine, this.handle);
    }

    @Override
    public Collection<GpuSurface.PresentMode> supportedPresentModes() {
        return EnumSet.of(GpuSurface.PresentMode.IMMEDIATE, GpuSurface.PresentMode.FIFO);
    }
}
