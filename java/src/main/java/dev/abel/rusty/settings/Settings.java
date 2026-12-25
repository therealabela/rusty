package dev.abel.rusty.settings;

import com.google.gson.GsonBuilder;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.EnumSet;
import net.fabricmc.loader.api.FabricLoader;

/** Which parts are on. Saved in config/rusty.json. -Drusty.off=waterCulling,fogShaders switches parts off for one launch, for races, and -Drusty.on=... on. */
public final class Settings {
    private static final Path FILE = FabricLoader.getInstance().getConfigDir().resolve("rusty.json");
    private static final EnumSet<Part> ON = EnumSet.noneOf(Part.class);
    private static Listener listener;

    public interface Listener {
        void set(Part part, boolean on);
    }

    static {
        for (Part p : Part.values()) {
            if (p.normally) {
                ON.add(p);
            }
        }
        if (Files.exists(FILE)) {
            try {
                JsonObject o = JsonParser.parseString(Files.readString(FILE)).getAsJsonObject();
                for (Part p : Part.values()) {
                    if (o.has(p.key)) {
                        if (o.get(p.key).getAsBoolean()) {
                            ON.add(p);
                        } else {
                            ON.remove(p);
                        }
                    }
                }
            } catch (Exception e) {
                System.err.println("[Rusty] could not read " + FILE.getFileName() + ", using the defaults: " + e);
            }
        }
        for (String off : System.getProperty("rusty.off", "").split(",")) {
            ON.removeIf(p -> p.key.equals(off.trim()));
        }
        for (String on : System.getProperty("rusty.on", "").split(",")) {
            for (Part p : Part.values()) {
                if (p.key.equals(on.trim())) {
                    ON.add(p);
                }
            }
        }
    }

    private Settings() {
    }

    public static boolean on(Part p) {
        return ON.contains(p);
    }

    public static void set(Part p, boolean on) {
        if (on ? ON.add(p) : ON.remove(p)) {
            if (listener != null) {
                listener.set(p, on);
            }
        }
    }

    /** The running engine: told about every part now, and about each change later. */
    public static void attach(Listener l) {
        listener = l;
        for (Part p : Part.values()) {
            l.set(p, on(p));
        }
    }

    public static void save() {
        JsonObject o = new JsonObject();
        for (Part p : Part.values()) {
            o.addProperty(p.key, on(p));
        }
        try {
            Files.createDirectories(FILE.getParent());
            Path temp = FILE.resolveSibling("rusty.json.new");
            Files.writeString(temp, new GsonBuilder().setPrettyPrinting().create().toJson(o) + "\n");
            Files.move(temp, FILE, StandardCopyOption.REPLACE_EXISTING);
        } catch (Exception e) {
            System.err.println("[Rusty] could not save the settings: " + e);
        }
    }
}
