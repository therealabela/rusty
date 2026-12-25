package dev.abel.rusty;

import com.mojang.blaze3d.GLFWErrorCapture;
import com.mojang.blaze3d.shaders.GpuDebugOptions;
import com.mojang.blaze3d.shaders.ShaderSource;
import com.mojang.blaze3d.systems.BackendCreationException;
import com.mojang.blaze3d.systems.GpuBackend;
import com.mojang.blaze3d.systems.GpuDevice;
import org.lwjgl.glfw.GLFW;

/** The entry Minecraft tries when Graphics API is set to Rusty. */
public final class RustyBackend implements GpuBackend {
    static final String VERSION = "0.1.0";

    @Override
    public String getName() {
        return "Rusty";
    }

    @Override
    public void setWindowHints() {
        GLFW.glfwWindowHint(GLFW.GLFW_CLIENT_API, GLFW.GLFW_NO_API);
    }

    @Override
    public void handleWindowCreationErrors(GLFWErrorCapture.Error error) throws BackendCreationException {
        throw new BackendCreationException("Could not make a window for Rusty" + (error == null ? "" : ": " + error), BackendCreationException.Reason.GLFW_ERROR);
    }

    @Override
    public GpuDevice createDevice(long window, ShaderSource shaders, GpuDebugOptions debug, Runnable criticalShaders) throws BackendCreationException {
        String os = System.getProperty("os.name", "");
        if (!os.startsWith("Mac") || !"aarch64".equals(System.getProperty("os.arch"))) {
            throw new BackendCreationException("Rusty needs an Apple Silicon Mac", BackendCreationException.Reason.OTHER);
        }
        long engine;
        try {
            engine = Native.init();
        } catch (Throwable t) {
            throw new BackendCreationException("Rusty's engine did not load: " + t, BackendCreationException.Reason.OTHER);
        }
        if (engine == 0) {
            throw new BackendCreationException("Metal is not available", BackendCreationException.Reason.OTHER);
        }
        Packs.start(engine);
        return new GpuDevice(Packs.current().device(engine, shaders), criticalShaders);
    }
}
