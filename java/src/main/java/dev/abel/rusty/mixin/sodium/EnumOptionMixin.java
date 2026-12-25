package dev.abel.rusty.mixin.sodium;

import java.util.function.Function;
import net.caffeinemc.mods.sodium.client.config.structure.EnumOption;
import net.minecraft.client.PreferredGraphicsApi;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Mutable;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** The settings screen has a list with one name per graphics API, made for the three the game comes with. */
@Mixin(EnumOption.class)
abstract class EnumOptionMixin<E extends Enum<E>> {
    @Shadow
    @Final
    public Class<E> enumClass;

    @Shadow
    @Final
    @Mutable
    private Function<E, Component> elementNameProvider;

    @Inject(method = "<init>", at = @At("RETURN"))
    private void rusty$name(CallbackInfo ci) {
        if (this.enumClass == (Class<?>) PreferredGraphicsApi.class) {
            Function<E, Component> names = this.elementNameProvider;
            this.elementNameProvider = api -> ((PreferredGraphicsApi) (Object) api).getSerializedName().equals("rusty") ? Component.literal("Rusty") : names.apply(api);
        }
    }
}
