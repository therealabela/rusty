package dev.abel.rusty.mixin.vitrail;

import com.mojang.blaze3d.pipeline.CompiledRenderPipeline;
import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.shaders.ShaderSource;
import com.mojang.blaze3d.systems.GpuDevice;
import dev.abel.rusty.Packs;
import dev.abel.rusty.RustyDevice;
import dev.abel.rusty.packs.Prebuilt;
import dev.vitrail.render.AheadCompiler;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/** Vitrail builds the shaders a pack might need in the background, so nothing freezes the first time it is on screen. */
@Mixin(value = AheadCompiler.class, remap = false)
abstract class AheadCompilerMixin {
    @Inject(method = "available", at = @At("HEAD"), cancellable = true)
    private static void rusty$available(GpuDevice device, CallbackInfoReturnable<Boolean> cir) {
        if (Packs.served() && RustyDevice.current() != null) {
            cir.setReturnValue(true);
        }
    }

    @Inject(method = "open", at = @At("HEAD"), cancellable = true)
    private static void rusty$open(GpuDevice device, CallbackInfoReturnable<AheadCompiler> cir) {
        if (Packs.served()) {
            cir.setReturnValue(AheadCompilerAccess.rusty$create(null));
        }
    }

    @Inject(method = "build", at = @At("HEAD"), cancellable = true)
    private void rusty$build(RenderPipeline pipeline, ShaderSource source, CallbackInfoReturnable<AheadCompiler.Ahead> cir) throws AheadCompiler.Refused {
        RustyDevice device = RustyDevice.current();
        if (Packs.served() && device != null) {
            CompiledRenderPipeline made = device.ahead(pipeline, source);
            if (made == null) {
                throw RefusedAccess.rusty$create("Rusty could not build it yet");
            }
            AheadCompiler.Ahead ahead = AheadAccess.rusty$create(null);
            ((Prebuilt) (Object) ahead).rusty$hold(device, made);
            cir.setReturnValue(ahead);
        }
    }
}
