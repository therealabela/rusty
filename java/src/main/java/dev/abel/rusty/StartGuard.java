package dev.abel.rusty;

import net.minecraft.client.Minecraft;
import net.minecraft.client.PreferredGraphicsApi;
import org.slf4j.LoggerFactory;

/** If the game broke down while starting on Rusty, the next start uses Vulkan, just like Vulkan itself falls back. */
public final class StartGuard {
    public static boolean lastStartBroke;

    private StartGuard() {
    }

    /** True if Rusty has to sit this start out. It can be picked again in the settings. */
    public static boolean sitOut() {
        if (!lastStartBroke) {
            return false;
        }
        LoggerFactory.getLogger("Rusty").warn("The last start did not finish, so this one uses Vulkan. Rusty can be picked again in Video Settings, Graphics API");
        Minecraft mc = Minecraft.getInstance();
        if (mc != null && mc.options != null) {
            mc.options.preferredGraphicsBackend().set(PreferredGraphicsApi.VULKAN);
            mc.options.save();
        }
        return true;
    }
}
