package dev.abel.rusty.settings;

/** Every part of Rusty that can be switched off on its own. The order is the number the engine knows it by, so only ever add to the end. */
public enum Part {
    TERRAIN("terrainCulling", "Hidden block culling", true, "Skips block faces that something else covers. The biggest boost, most of all in forests and caves."),
    FOG("fogShaders", "Fog shaders", true, "Works out the fog shape once per frame instead of once per pixel. Helps when Sodium Extra is installed."),
    SCREEN("neverWait", "Never wait for the screen", true, "Keeps rendering when the screen is still busy with older frames. Only matters with VSync off."),
    WATER("waterCulling", "Water and glass culling", false, "Skips chunks of water, ice and stained glass when enough of it is hidden to make up for checking."),
    CLOUDS("cloudCulling", "Cloud culling", false, "Skips the clouds when the terrain hides all of them, like in a cave."),
    THREAD("ownThread", "Own thread", true, "Prepares each frame for the graphics chip on another CPU core, so the game can already start on the next one."),
    PACKS("shaderPacks", "Shader packs", true, "Lets Vitrail draw shader packs with Rusty. Changing this takes effect the next time the game starts.");

    public final String key;
    public final String title;
    /** Parts that did not make the game faster in any test start switched off. */
    public final boolean normally;
    public final String about;

    Part(String key, String title, boolean normally, String about) {
        this.key = key;
        this.title = title;
        this.normally = normally;
        this.about = about;
    }
}
