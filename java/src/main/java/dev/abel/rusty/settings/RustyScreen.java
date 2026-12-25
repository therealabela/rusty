package dev.abel.rusty.settings;

import dev.abel.rusty.RustyDevice;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.CycleButton;
import net.minecraft.client.gui.components.StringWidget;
import net.minecraft.client.gui.components.Tooltip;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.network.chat.CommonComponents;
import net.minecraft.network.chat.Component;

/** One switch for every part of Rusty. Changes apply right away. */
public final class RustyScreen extends Screen {
    private static final int WIDTH = 240;
    private static final int ROW = 24;
    private final Screen parent;

    public RustyScreen(Screen parent) {
        super(Component.literal("Rusty"));
        this.parent = parent;
    }

    @Override
    protected void init() {
        int left = (this.width - WIDTH) / 2;
        int y = Math.max(20, this.height / 2 - (Part.values().length + 2) * ROW / 2);
        this.line(this.title, y);
        this.line(Component.literal(RustyDevice.running() ? "Drawing the game right now" : "Off. Pick it in Video Settings, Graphics API"), y + 12);
        y += ROW + 6;
        for (Part p : Part.values()) {
            this.addRenderableWidget(CycleButton.onOffBuilder(Settings.on(p))
                .withTooltip(on -> Tooltip.create(Component.literal(p.about)))
                .create(left, y, WIDTH, 20, Component.literal(p.title), (button, on) -> Settings.set(p, on)));
            y += ROW;
        }
        this.addRenderableWidget(Button.builder(CommonComponents.GUI_DONE, b -> this.onClose()).bounds(left, y + 6, WIDTH, 20).build());
    }

    private void line(Component text, int y) {
        int w = this.font.width(text);
        this.addRenderableWidget(new StringWidget((this.width - w) / 2, y, w, 9, text, this.font));
    }

    @Override
    public void removed() {
        Settings.save();
    }

    @Override
    public void onClose() {
        this.minecraft.gui.setScreen(this.parent);
    }
}
