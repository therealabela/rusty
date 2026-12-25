package dev.abel.rusty.mixin.vitrail;

import com.mojang.blaze3d.vulkan.VulkanRenderPipeline;
import dev.vitrail.render.AheadCompiler;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Invoker;

@Mixin(value = AheadCompiler.Ahead.class, remap = false)
public interface AheadAccess {
    @Invoker("<init>")
    static AheadCompiler.Ahead rusty$create(VulkanRenderPipeline built) {
        throw new AssertionError();
    }
}
