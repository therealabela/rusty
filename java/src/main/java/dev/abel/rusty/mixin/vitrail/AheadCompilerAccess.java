package dev.abel.rusty.mixin.vitrail;

import com.mojang.blaze3d.vulkan.VulkanDevice;
import dev.vitrail.render.AheadCompiler;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Invoker;

@Mixin(value = AheadCompiler.class, remap = false)
public interface AheadCompilerAccess {
    @Invoker("<init>")
    static AheadCompiler rusty$create(VulkanDevice device) {
        throw new AssertionError();
    }
}
