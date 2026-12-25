package dev.abel.rusty.mixin.vitrail;

import com.mojang.blaze3d.pipeline.CompiledRenderPipeline;
import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.systems.GpuDevice;
import dev.abel.rusty.RustyDevice;
import dev.abel.rusty.packs.Prebuilt;
import dev.vitrail.render.AheadCompiler;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(value = AheadCompiler.Ahead.class, remap = false)
abstract class AheadMixin implements Prebuilt {
    @Unique
    private RustyDevice rusty$device;
    @Unique
    private CompiledRenderPipeline rusty$made;

    @Override
    public void rusty$hold(RustyDevice device, CompiledRenderPipeline made) {
        this.rusty$device = device;
        this.rusty$made = made;
    }

    @Inject(method = "adopt", at = @At("HEAD"), cancellable = true)
    private void rusty$adopt(GpuDevice device, RenderPipeline pipeline, CallbackInfoReturnable<Boolean> cir) {
        if (this.rusty$made != null) {
            cir.setReturnValue(this.rusty$device.adopt(pipeline, this.rusty$made));
        }
    }

    @Inject(method = "destroy", at = @At("HEAD"), cancellable = true)
    private void rusty$destroy(CallbackInfo ci) {
        if (this.rusty$made != null) {
            this.rusty$device.scrap(this.rusty$made);
            ci.cancel();
        }
    }
}
