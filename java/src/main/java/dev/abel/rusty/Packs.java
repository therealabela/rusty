package dev.abel.rusty;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.shaders.ShaderSource;
import com.mojang.blaze3d.systems.CommandEncoderBackend;
import java.nio.ByteBuffer;
import dev.abel.rusty.settings.Part;
import dev.abel.rusty.settings.Settings;
import net.fabricmc.loader.api.FabricLoader;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/** What a shader pack mod needs from the engine, and the other way around. This version is for when there is none. */
public class Packs {
    private static final Logger LOGGER = LoggerFactory.getLogger("Rusty");
    private static Packs current = new Packs();
    private static boolean served;

    /** Called once per device. If the pack mod is not the one Rusty knows, packs stay off and everything else works. */
    static void start(long engine) {
        served = false;
        current = new Packs();
        if (Settings.on(Part.PACKS) && FabricLoader.getInstance().isModLoaded("vitrail")) {
            try {
                Packs p = (Packs) Class.forName("dev.abel.rusty.packs.VitrailPacks").getConstructor(boolean.class).newInstance(Native.smoothFloats(engine));
                current = p;
                served = true;
            } catch (ReflectiveOperationException | LinkageError e) {
                LOGGER.error("[Rusty] This version of Vitrail does not fit, so shader packs are off", e);
            }
        }
    }

    public static Packs current() {
        return current;
    }

    /** Whether packs can be drawn with Rusty. */
    public static boolean served() {
        return served && RustyDevice.running();
    }

    protected RustyDevice device(long engine, ShaderSource shaders) {
        return new RustyDevice(engine, shaders);
    }

    protected RustyEncoder encoder(RustyDevice device, long engine) {
        return new RustyEncoder(device, engine);
    }

    /** A chance to change a compiled shader. Takes over the memory it is given. */
    protected ByteBuffer polish(String file, ByteBuffer spirv) {
        return spirv;
    }

    /** Whether the view being made now should show red in all channels. */
    protected boolean redOnly() {
        return false;
    }

    /** Pipelines that have to survive the game throwing all of them away. */
    protected boolean keep(RenderPipeline pipeline) {
        return false;
    }

    /** Something is about to be copied outside of any pass. */
    protected void beforeCopy() {
    }
}
