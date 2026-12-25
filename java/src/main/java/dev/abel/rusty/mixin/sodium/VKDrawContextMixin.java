package dev.abel.rusty.mixin.sodium;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.systems.RenderPass;
import dev.abel.rusty.RustyPass;
import net.caffeinemc.mods.sodium.client.gpu.device.context.DrawContext;
import net.caffeinemc.mods.sodium.client.gpu.device.context.VKDrawContext;
import net.caffeinemc.mods.sodium.client.render.chunk.region.RenderRegion;
import net.caffeinemc.mods.sodium.client.render.viewport.CameraTransform;
import net.caffeinemc.mods.sodium.mixin.core.RenderPassAccessor;
import org.lwjgl.system.MemoryStack;
import org.lwjgl.system.MemoryUtil;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** Goes after other mods that add something to the start of a draw, because it ends the method early. */
@Mixin(value = VKDrawContext.class, priority = 2000)
abstract class VKDrawContextMixin extends DrawContext {
    @Unique
    private RustyPass rusty$pass;

    @Inject(method = "setContext", at = @At("HEAD"), cancellable = true)
    private void rusty$setContext(RenderPass pass, RenderPipeline pipeline, CallbackInfo ci) {
        this.rusty$pass = null;
        if (((RenderPassAccessor) (Object) pass).getBackend() instanceof RustyPass rusty) {
            this.pass = pass;
            this.rusty$pass = rusty;
            ci.cancel();
        }
    }

    @Inject(method = "updateData", at = @At("HEAD"), cancellable = true)
    private void rusty$updateData(RenderRegion region, CameraTransform camera, CallbackInfo ci) {
        if (this.rusty$pass == null) {
            return;
        }
        try (MemoryStack stack = MemoryStack.stackPush()) {
            long p = stack.nmalloc(8, 32);
            MemoryUtil.memPutFloat(p, getCameraTranslation(region.getOriginX(), camera.intX, camera.fracX));
            MemoryUtil.memPutFloat(p + 4, getCameraTranslation(region.getOriginY(), camera.intY, camera.fracY));
            MemoryUtil.memPutFloat(p + 8, getCameraTranslation(region.getOriginZ(), camera.intZ, camera.fracZ));
            MemoryUtil.memPutInt(p + 12, Math.toIntExact(System.currentTimeMillis() - region.getCreationTime()));
            MemoryUtil.memPutInt(p + 16, region.getId());
            // The shader reads 20 bytes, but Metal sizes the block in steps of 16.
            MemoryUtil.memPutInt(p + 20, 0);
            MemoryUtil.memPutLong(p + 24, 0);
            this.rusty$pass.pushConstants(p, 32);
        }
        ci.cancel();
    }
}
