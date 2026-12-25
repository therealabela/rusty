package dev.abel.rusty.mixin.vitrail;

import dev.abel.rusty.Packs;
import dev.vitrail.HostReport;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/** Vitrail only draws on Vulkan. Rusty answers everything it needs, so it may draw there too. */
@Mixin(value = HostReport.class, remap = false)
abstract class HostReportMixin {
    @Inject(method = "otherBackend", at = @At("HEAD"), cancellable = true)
    private static void rusty$welcome(CallbackInfoReturnable<Boolean> cir) {
        if (Packs.served()) {
            cir.setReturnValue(false);
        }
    }
}
