package dev.abel.rusty.packs;

import com.mojang.blaze3d.pipeline.CompiledRenderPipeline;
import dev.abel.rusty.RustyDevice;

/** Something Vitrail built ahead of time that holds one of Rusty's pipelines. */
public interface Prebuilt {
    void rusty$hold(RustyDevice device, CompiledRenderPipeline made);
}
