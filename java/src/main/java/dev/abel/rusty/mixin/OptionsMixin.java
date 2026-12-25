package dev.abel.rusty.mixin;

import dev.abel.rusty.StartGuard;
import java.io.File;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Options;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** The game clears this mark while it starts, so it has to be read right after the options are loaded. */
@Mixin(Options.class)
abstract class OptionsMixin {
    @Shadow
    public boolean startedCleanly;

    @Inject(method = "<init>", at = @At("RETURN"))
    private void rusty$loaded(Minecraft minecraft, File folder, CallbackInfo ci) {
        StartGuard.lastStartBroke = !this.startedCleanly;
    }
}
