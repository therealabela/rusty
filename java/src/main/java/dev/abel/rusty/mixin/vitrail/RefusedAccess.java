package dev.abel.rusty.mixin.vitrail;

import dev.vitrail.render.AheadCompiler;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Invoker;

@Mixin(value = AheadCompiler.Refused.class, remap = false)
public interface RefusedAccess {
    @Invoker("<init>")
    static AheadCompiler.Refused rusty$create(String message) {
        throw new AssertionError();
    }
}
