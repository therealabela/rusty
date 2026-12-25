package dev.abel.bench;

import java.lang.reflect.Method;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.Locale;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import net.minecraft.client.server.IntegratedServer;

/**
 * Loads a world, parks the camera, waits, then times frames and saves a picture.
 * -Dbench.out=folder/name -Dbench.warm=seconds -Dbench.secs=seconds -Dbench.cmds="a;b;c" -Dbench.spin=degrees per second
 */
public final class Bench {
    private static final String OUT = System.getProperty("bench.out");
    private static final double WARM = Double.parseDouble(System.getProperty("bench.warm", "20"));
    private static final double SECS = Double.parseDouble(System.getProperty("bench.secs", "10"));
    private static final float YAW = Float.parseFloat(System.getProperty("bench.yaw", "0"));
    private static final float PITCH = Float.parseFloat(System.getProperty("bench.pitch", "10"));
    private static final double SPIN = Double.parseDouble(System.getProperty("bench.spin", "0"));
    private static final double FLY = Double.parseDouble(System.getProperty("bench.fly", "0"));
    private static double[] home;
    private static long joined;
    private static long last;
    private static int n;
    private static final long[] times = new long[4_000_000];
    private static final long[] stats = new long[9];
    /** Every frame on its own: draws, GPU, encoding and waiting, for the timeline. */
    private static final int[][] each = new int[4][1_000_000];
    private static boolean setup;
    private static boolean shot;
    private static long doneAt;

    public static void frame(Minecraft mc) {
        if (OUT == null || mc.player == null || mc.level == null) {
            return;
        }
        long now = System.nanoTime();
        if (opened != 0 && now - opened > 1_500_000_000L) {
            opened = 0;
            Screenshot.takeScreenshot(mc.gameRenderer.mainRenderTarget(), image -> {
                try (image) {
                    image.writeToFile(Path.of(OUT + "-screen.png"));
                } catch (Exception e) {
                    e.printStackTrace();
                }
                mc.execute(mc::stop);
            });
        }
        if (tourAt != 0 && now > tourAt) {
            tour(mc, now);
        }
        if (joined == 0) {
            joined = now;
            back = String.format(Locale.ROOT, "%.2f %.2f %.2f 0 10", mc.player.getX(), mc.player.getY(), mc.player.getZ());
            System.out.println("[bench] in world");
        }
        double t = (now - joined) / 1e9;
        IntegratedServer server = mc.getSingleplayerServer();
        if (!setup && t > 1 && server != null) {
            setup = true;
            server.execute(() -> {
                for (String c : System.getProperty("bench.cmds", "").split(";")) {
                    if (!c.isBlank()) {
                        server.getCommands().performPrefixedCommand(server.createCommandSourceStack(), c.trim());
                    }
                }
            });
        }
        // Popups blur the world behind them, which is not what is being measured.
        if (t > 3 && !shot && mc.gui.screen() != null) {
            System.out.println("[bench] closed " + mc.gui.screen().getClass().getName());
            mc.gui.setScreen(null);
        }
        float yaw = YAW + (float) (t > WARM && !shot && SPIN != 0 ? (t - WARM) * SPIN : 0);
        if (FLY != 0 && t > WARM && !shot) {
            // Straight ahead at a steady speed, in blocks per second, turning if asked to.
            if (home == null) {
                home = new double[]{mc.player.getX(), mc.player.getY(), mc.player.getZ(), t};
            }
            double step = (t - home[3]) * FLY;
            home[3] = t;
            home[0] -= Math.sin(Math.toRadians(yaw)) * step;
            home[2] += Math.cos(Math.toRadians(yaw)) * step;
            mc.player.setPos(home[0], home[1], home[2]);
            mc.player.setOldPosAndRot();
        }
        if (SHAKE && t > WARM && doneAt == 0) {
            shake(mc, server, t - WARM);
        }
        if (REBUILD > 0 && t > WARM && doneAt == 0) {
            rebuild(mc, now);
        }
        mc.player.setYRot(yaw);
        mc.player.setXRot(PITCH);
        mc.player.yRotO = yaw;
        mc.player.xRotO = PITCH;
        if (t > WARM && doneAt == 0) {
            if (last != 0 && n < times.length) {
                times[n++] = now - last;
                long[] s = rusty();
                if (s != null) {
                    for (int i = 0; i < 9; i++) {
                        stats[i] += s[i];
                    }
                    if (n <= each[0].length) {
                        for (int i = 0; i < 4; i++) {
                            each[i][n - 1] = (int) s[4 + i];
                        }
                    }
                }
            }
            last = now;
            if (REBUILD > 0 ? rounds >= REBUILD : t > WARM + SECS) {
                doneAt = now;
                report(mc);
                String capture = System.getenv("RUSTY_CAPTURE");
                if (capture != null) {
                    try {
                        Files.createFile(Path.of(capture + ".go"));
                    } catch (Exception e) {
                        e.printStackTrace();
                    }
                }
            }
        }
        if (doneAt != 0 && !shot && now - doneAt > 1_000_000_000L) {
            shot = true;
            Screenshot.takeScreenshot(mc.gameRenderer.mainRenderTarget(), image -> {
                try (image) {
                    image.writeToFile(Path.of(OUT + ".png"));
                    System.out.println("[bench] picture saved");
                } catch (Exception e) {
                    e.printStackTrace();
                }
                mc.execute(TOUR != null ? () -> tourAt = System.nanoTime() : SCREEN == null ? mc::stop : () -> open(mc));
            });
        }
    }

    /** -Dbench.shake=true: while timing, change something big twice a second. Everything is back to normal before the last picture. */
    private static final boolean SHAKE = Boolean.getBoolean("bench.shake");
    private static int shaken;

    private static void shake(Minecraft mc, IntegratedServer server, double t) {
        int step = (int) (t / 0.5);
        // The last ten seconds are for settling.
        if (step < shaken || t > SECS - 10) {
            return;
        }
        shaken = step + 1;
        String[] parts = {"TERRAIN", "FOG", "SCREEN", "WATER", "CLOUDS", "THREAD"};
        int[][] sizes = {{640, 360}, {1111, 777}, {300, 900}, {1280, 720}, {854, 480}, {1600, 300}};
        int round = step / 24;
        int k = step % 24;
        String did;
        if (k < 12) {
            String part = parts[k / 2];
            // Off for half a second, and then back to how it was.
            boolean normal = !part.equals("WATER") && !part.equals("CLOUDS");
            part(part, (k % 2 == 0) != normal);
            did = part + (k % 2 == 0 ? " switched" : " back");
        } else if (k < 18) {
            int[] z = sizes[(k + round) % sizes.length];
            org.lwjgl.glfw.GLFW.glfwSetWindowSize(mc.getWindow().handle(), z[0], z[1]);
            did = "size " + z[0] + "x" + z[1];
        } else if (k == 18 || k == 19) {
            mc.options.enableVsync().set(k == 18);
            did = "vsync " + (k == 18);
        } else if (k == 20) {
            mc.levelExtractor.allChanged();
            did = "all chunks again";
        } else if (k == 21) {
            mc.reloadResourcePacks();
            did = "resource reload";
        } else {
            boolean away = k == 22;
            server.execute(() -> server.getCommands().performPrefixedCommand(server.createCommandSourceStack(),
                away ? "execute in minecraft:the_nether run tp @a 0 70 0 0 10" : "execute in minecraft:overworld run tp @a " + back));
            did = away ? "to the nether" : "and back";
        }
        System.out.println("[bench] shake " + step + ": " + did);
    }

    /** -Dbench.rebuild=5: build all chunks in view again (F3+A), this many times, and time each round. */
    private static final int REBUILD = Integer.getInteger("bench.rebuild", 0);
    private static int rounds = -1, settled, framesInRound;
    private static long began, lastFrame, slowest, complete;
    private static java.util.Map<Long, Long> cpu;

    private static void rebuild(Minecraft mc, long now) {
        if (rounds >= 0) {
            framesInRound++;
            slowest = Math.max(slowest, now - lastFrame);
            if (mc.levelRenderer.hasRenderedAllSections() && framesInRound > 3) {
                if (settled++ == 0) {
                    complete = now;
                }
            } else {
                settled = 0;
            }
        }
        lastFrame = now;
        // Half a second without anything left to do, then the next round.
        if (rounds >= 0 && (settled == 0 || now - complete < 500_000_000L)) {
            return;
        }
        if (rounds >= 0) {
            StringBuilder line = new StringBuilder();
            java.util.Map<String, Long> used = new java.util.HashMap<>();
            cpu().forEach((id, ns) -> used.merge(name(id), ns - cpu.getOrDefault(id, 0L), Long::sum));
            used.entrySet().stream()
                .filter(e -> e.getValue() > 20_000_000L).sorted((a, b) -> Long.compare(b.getValue(), a.getValue()))
                .forEach(e -> line.append(String.format(Locale.ROOT, ", %s %d", e.getKey(), e.getValue() / 1_000_000)));
            System.out.printf(Locale.ROOT, "[bench] rebuild %d: %d sections in %.0f ms, slowest frame %.1f ms; processor ms%s%n",
                rounds + 1, mc.levelExtractor.countRenderedSections(), (complete - began) / 1e6, slowest / 1e6, line.substring(Math.min(1, line.length())));
        }
        rounds++;
        settled = framesInRound = 0;
        slowest = 0;
        if (rounds < REBUILD) {
            cpu = cpu();
            began = System.nanoTime();
            mc.levelExtractor.allChanged();
        }
    }

    private static final java.util.Map<Long, String> NAMES = new java.util.HashMap<>();

    private static String name(long id) {
        return NAMES.get(id);
    }

    /** Processor time per thread. */
    private static java.util.Map<Long, Long> cpu() {
        java.lang.management.ThreadMXBean m = java.lang.management.ManagementFactory.getThreadMXBean();
        java.util.Map<Long, Long> all = new java.util.HashMap<>();
        for (java.lang.management.ThreadInfo i : m.getThreadInfo(m.getAllThreadIds())) {
            if (i != null) {
                NAMES.put(i.getThreadId(), i.getThreadName().replaceAll("[-# ]*\\d+", ""));
                all.put(i.getThreadId(), Math.max(0, m.getThreadCpuTime(i.getThreadId())));
            }
        }
        return all;
    }

    private static String back = "0 100 0";

    private static void part(String name, boolean on) {
        try {
            Class<?> part = Class.forName("dev.abel.rusty.settings.Part");
            Object p = part.getField(name).get(null);
            Class.forName("dev.abel.rusty.settings.Settings").getMethod("set", part, boolean.class).invoke(null, p, on);
        } catch (ReflectiveOperationException e) {
            System.out.println("[bench] no such part: " + e);
        }
    }

    /** -Dbench.screen=class: afterwards, open this screen and take a picture of it too. */
    private static final String SCREEN = System.getProperty("bench.screen");
    private static long opened;

    private static void open(Minecraft mc) {
        try {
            mc.gui.setScreen((net.minecraft.client.gui.screens.Screen) Class.forName(SCREEN).getConstructor(net.minecraft.client.gui.screens.Screen.class).newInstance((Object) null));
            opened = System.nanoTime();
        } catch (Exception e) {
            e.printStackTrace();
            mc.stop();
        }
    }

    /**
     * -Dbench.tour="press:Video Settings;shot": afterwards, use the menus like a player would. Steps: options, open:CLASS, press:TEXT,
     * hover:x,y and click:x,y (0 to 1 across the window), scroll:x,y,lines, shot, list, esc, and quit at the end.
     */
    private static final String TOUR = System.getProperty("bench.tour");
    private static long tourAt;
    private static int step, shots;

    private static void tour(Minecraft mc, long now) {
        tourAt = now + 400_000_000L;
        String[] steps = TOUR.split(";");
        if (step >= steps.length) {
            mc.options.save();
            System.out.println("[bench] tour done");
            mc.stop();
            tourAt = 0;
            return;
        }
        String[] s = steps[step++].trim().split(":", 2);
        net.minecraft.client.gui.screens.Screen screen = mc.gui.screen();
        System.out.println("[bench] tour " + String.join(" ", s) + " on " + (screen == null ? "the game" : screen.getClass().getSimpleName()));
        double[] at = s.length > 1 && s[1].matches("[-0-9.,]+") ? Arrays.stream(s[1].split(",")).mapToDouble(Double::parseDouble).toArray() : null;
        double x = at == null ? 0 : at[0] * mc.getWindow().getGuiScaledWidth(), y = at == null ? 0 : at[1] * mc.getWindow().getGuiScaledHeight();
        switch (s[0]) {
            case "options" -> mc.gui.setScreen(new net.minecraft.client.gui.screens.options.OptionsScreen(new net.minecraft.client.gui.screens.PauseScreen(true), mc.options, true));
            case "open" -> {
                try {
                    mc.gui.setScreen((net.minecraft.client.gui.screens.Screen) Class.forName(s[1]).getConstructor(net.minecraft.client.gui.screens.Screen.class).newInstance(new net.minecraft.client.gui.screens.PauseScreen(true)));
                } catch (ReflectiveOperationException e) {
                    System.out.println("[bench] tour: " + e);
                }
            }
            case "press" -> {
                if (!press(screen, screen, s[1])) {
                    System.out.println("[bench] tour: nothing called " + s[1]);
                }
            }
            case "list" -> press(screen, screen, null);
            case "hover", "click" -> {
                mouse(mc, at);
                if (s[0].equals("click")) {
                    click(screen, x, y);
                }
            }
            case "scroll" -> screen.mouseScrolled(x, y, 0, at[2]);
            case "esc" -> screen.onClose();
            case "shot" -> {
                String file = OUT + "-tour" + ++shots + ".png";
                Screenshot.takeScreenshot(mc.gameRenderer.mainRenderTarget(), image -> {
                    try (image) {
                        image.writeToFile(Path.of(file));
                    } catch (Exception e) {
                        e.printStackTrace();
                    }
                });
            }
            default -> System.out.println("[bench] tour: no such step " + s[0]);
        }
    }

    private static void click(net.minecraft.client.gui.screens.Screen screen, double x, double y) {
        var event = new net.minecraft.client.input.MouseButtonEvent(x, y, new net.minecraft.client.input.MouseButtonInfo(0, 0));
        screen.mouseClicked(event, false);
        screen.mouseReleased(event);
    }

    /** Where the game thinks the mouse is. The real one is left alone. */
    private static void mouse(Minecraft mc, double[] at) {
        try {
            for (int i = 0; i < 2; i++) {
                var f = net.minecraft.client.MouseHandler.class.getDeclaredField(i == 0 ? "xpos" : "ypos");
                f.setAccessible(true);
                f.setDouble(mc.mouseHandler, at[i] * (i == 0 ? mc.getWindow().getScreenWidth() : mc.getWindow().getScreenHeight()));
            }
        } catch (ReflectiveOperationException e) {
            System.out.println("[bench] tour: " + e);
        }
    }

    /** Clicks the first button whose text has this in it. Without a text, prints what there is. */
    private static boolean press(net.minecraft.client.gui.screens.Screen screen, net.minecraft.client.gui.components.events.ContainerEventHandler in, String text) {
        for (var c : in.children()) {
            if (c instanceof net.minecraft.client.gui.components.AbstractWidget w) {
                if (text == null) {
                    System.out.println("[bench]   " + w.getClass().getSimpleName() + " \"" + w.getMessage().getString() + "\" at " + w.getX() + "," + w.getY() + " " + w.getWidth() + "x" + w.getHeight());
                } else if (w.getMessage().getString().contains(text)) {
                    click(screen, w.getX() + w.getWidth() / 2.0, w.getY() + w.getHeight() / 2.0);
                    return true;
                }
            }
            if (c instanceof net.minecraft.client.gui.components.events.ContainerEventHandler h && press(screen, h, text)) {
                return true;
            }
        }
        return false;
    }

    private static Method statsMethod;

    private static long[] rusty() {
        try {
            if (statsMethod == null) {
                statsMethod = Class.forName("dev.abel.rusty.RustyDevice").getMethod("stats");
            }
            return (long[]) statsMethod.invoke(null);
        } catch (Throwable t) {
            return null;
        }
    }

    /** -Dbench.pick=vulkan: at the end, pick this graphics API the way the settings screen does, for the next start. */
    private static void pick(Minecraft mc) {
        String name = System.getProperty("bench.pick");
        if (name == null) {
            return;
        }
        for (net.minecraft.client.PreferredGraphicsApi api : net.minecraft.client.PreferredGraphicsApi.values()) {
            if (api.getSerializedName().equals(name)) {
                mc.options.preferredGraphicsBackend().set(api);
                mc.options.save();
                System.out.println("[bench] picked " + name);
            }
        }
    }

    private static void report(Minecraft mc) {
        pick(mc);
        long[] a = Arrays.copyOf(times, n);
        Arrays.sort(a);
        double total = Arrays.stream(a).sum() / 1e9;
        double worst = Arrays.stream(a, (int) (n * 0.99), n).average().orElse(0);
        String r = String.format(Locale.ROOT, "{\"backend\":\"%s\",\"w\":%d,\"h\":%d,\"frames\":%d,\"fps\":%.1f,\"low1\":%.1f,\"p50ms\":%.3f,\"p99ms\":%.3f,\"maxms\":%.2f",
            com.mojang.blaze3d.systems.RenderSystem.getDevice().getDeviceInfo().backendName(), mc.getWindow().getWidth(), mc.getWindow().getHeight(),
            n, n / total, 1e9 / worst, a[n / 2] / 1e6, a[(int) (n * 0.99)] / 1e6, a[n - 1] / 1e6);
        if (stats[0] > 0) {
            r += String.format(Locale.ROOT, ",\"passes\":%.1f,\"merged\":%.1f,\"foldedClears\":%.1f,\"blits\":%.1f,\"draws\":%.0f,\"gpums\":%.3f,\"encodems\":%.3f,\"waitms\":%.3f,\"shownPerSec\":%.0f",
                (double) stats[0] / n, (double) stats[1] / n, (double) stats[2] / n, (double) stats[3] / n, (double) stats[4] / n, stats[5] / 1e6 / n, stats[6] / 1e6 / n, stats[7] / 1e6 / n, stats[8] / total);
        }
        r += "}";
        System.out.println("[bench] " + r);
        try {
            Files.writeString(Path.of(OUT + ".json"), r + "\n");
            StringBuilder csv = new StringBuilder("ns,draws,gpu,encode,wait\n");
            for (int i = 0; i < Math.min(n, each[0].length); i++) {
                csv.append(times[i]).append(',').append(each[0][i]).append(',').append(each[1][i]).append(',').append(each[2][i]).append(',').append(each[3][i]).append('\n');
            }
            Files.writeString(Path.of(OUT + ".csv"), csv);
        } catch (Exception e) {
            e.printStackTrace();
        }
    }
}
