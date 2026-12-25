package dev.abel.rusty.mixin;

import com.mojang.blaze3d.opengl.GlBackend;
import com.mojang.blaze3d.systems.GpuBackend;
import com.mojang.blaze3d.vulkan.VulkanBackend;
import dev.abel.rusty.RustyBackend;
import dev.abel.rusty.StartGuard;
import java.util.Arrays;
import net.minecraft.client.PreferredGraphicsApi;
import net.minecraft.network.chat.Component;
import org.objectweb.asm.Opcodes;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Mutable;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.gen.Invoker;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/** Adds "Rusty" to Options, Video Settings, Graphics API. */
@Mixin(PreferredGraphicsApi.class)
abstract class PreferredGraphicsApiMixin {
    @Shadow
    @Final
    @Mutable
    private static PreferredGraphicsApi[] $VALUES;

    @Shadow
    @Final
    private String serializedName;

    @Invoker("<init>")
    private static PreferredGraphicsApi rusty$make(String name, int ordinal, String serializedName, String key) {
        throw new AssertionError();
    }

    @Inject(method = "<clinit>", at = @At(value = "FIELD", target = "Lnet/minecraft/client/PreferredGraphicsApi;$VALUES:[Lnet/minecraft/client/PreferredGraphicsApi;", opcode = Opcodes.PUTSTATIC, shift = At.Shift.AFTER))
    private static void rusty$add(CallbackInfo ci) {
        PreferredGraphicsApi[] more = Arrays.copyOf($VALUES, $VALUES.length + 1);
        more[$VALUES.length] = rusty$make("RUSTY", $VALUES.length, "rusty", "options.graphicsApi.rusty");
        $VALUES = more;
    }

    @Inject(method = "caption", at = @At("HEAD"), cancellable = true)
    private void rusty$caption(CallbackInfoReturnable<Component> cir) {
        if (this.serializedName.equals("rusty")) {
            cir.setReturnValue(Component.literal("Rusty"));
        }
    }

    @Inject(method = "getBackendsToTry", at = @At("HEAD"), cancellable = true)
    private void rusty$backends(CallbackInfoReturnable<GpuBackend[]> cir) {
        if (this.serializedName.equals("rusty")) {
            cir.setReturnValue(StartGuard.sitOut()
                ? new GpuBackend[]{new VulkanBackend(), new GlBackend()}
                : new GpuBackend[]{new RustyBackend(), new VulkanBackend(), new GlBackend()});
        }
    }
}
