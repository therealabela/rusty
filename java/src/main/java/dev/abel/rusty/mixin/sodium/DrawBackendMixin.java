package dev.abel.rusty.mixin.sodium;

import com.mojang.blaze3d.systems.RenderSystem;
import dev.abel.rusty.RustyDevice;
import net.caffeinemc.mods.sodium.client.gpu.device.backend.DrawBackend;
import net.caffeinemc.mods.sodium.mixin.core.GpuDeviceAccessor;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/** Sodium only knows OpenGL and Vulkan. Rusty takes the same draws as its Vulkan multi-draw path. */
@Mixin(DrawBackend.class)
abstract class DrawBackendMixin {
    @Inject(method = "chooseBackend", at = @At("HEAD"), cancellable = true)
    private static void rusty$choose(CallbackInfoReturnable<DrawBackend> cir) {
        if (((GpuDeviceAccessor) (Object) RenderSystem.getDevice()).sodium$getBackend() instanceof RustyDevice) {
            cir.setReturnValue(DrawBackend.VK_MULTIDRAW);
        }
    }
}
