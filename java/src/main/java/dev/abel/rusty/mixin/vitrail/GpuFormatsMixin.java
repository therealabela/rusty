package dev.abel.rusty.mixin.vitrail;

import com.mojang.blaze3d.GpuFormat;
import dev.abel.rusty.Packs;
import dev.abel.rusty.packs.VitrailPacks;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(targets = "dev.vitrail.render.GpuFormats", remap = false)
abstract class GpuFormatsMixin {
    @Inject(method = "feature", at = @At("HEAD"), cancellable = true)
    private static void rusty$answer(GpuFormat format, int bit, boolean absent, CallbackInfoReturnable<Boolean> cir) {
        if (Packs.served()) {
            cir.setReturnValue(VitrailPacks.can(format, bit));
        }
    }
}
