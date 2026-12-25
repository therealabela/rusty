<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="art/banner-dark.svg">
    <img alt="Rusty, alpha" src="art/banner-light.svg" width="100%">
  </picture>
</p>

<p align="center">
  <b>A graphics engine for Minecraft, written in Rust. It takes the place of Vulkan and OpenGL on a Mac.</b>
</p>

<p align="center">
  <img alt="Minecraft 26.2" src="https://img.shields.io/badge/Minecraft-26.2-5DB398?style=flat-square">
  <img alt="Mac with Apple silicon" src="https://img.shields.io/badge/Mac-Apple%20silicon-5DB398?style=flat-square">
  <a href="LICENSE"><img alt="License: LGPL-3.0" src="https://img.shields.io/badge/license-LGPL--3.0-CB7143?style=flat-square"></a>
</p>

## Up to 1.7 times the fps of Vulkan on an M2 Mac mini

<img alt="The same turn in the same forest, Vulkan on the left and Rusty on the right, each with the game's fps counter" src="art/vulkan-vs-rusty.webp" width="100%">

Same world, same spot, same turn. The counters are the game's own, made bigger. This was filmed while turning, with the screen being recorded, and there Rusty is about 1.3 times as fast. The numbers below were measured without recording.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="art/fps-dark.svg">
  <img alt="Bar chart of frames per second, Rusty next to Vulkan, in five scenes" src="art/fps-light.svg" width="100%">
</picture>

<details>
<summary>The numbers as a table, with the slowest moments</summary>

| Place | Vulkan | Rusty | Times the fps | Slowest 1%, Vulkan | Slowest 1%, Rusty | Longest frame, Vulkan | Longest frame, Rusty |
|---|---|---|---|---|---|---|---|
| Forest, standing still | 456 fps | 789 fps | 1.73 | 223 fps | 312 fps | 18 ms | 24 ms |
| Desert flight, flying in a circle | 389 fps | 578 fps | 1.48 | 132 fps | 175 fps | 23 ms | 27 ms |
| Flight, Mellow, with the shader pack | 157 fps | 224 fps | 1.43 | 59 fps | 77 fps | 63 ms | 55 ms |
| The End, standing still | 2,089 fps | 2,421 fps | 1.16 | 579 fps | 665 fps | 16 ms | 13 ms |
| The Nether, standing still | 1,344 fps | 1,506 fps | 1.12 | 435 fps | 423 fps | 14 ms | 29 ms |

</details>

**How it was measured:** a Mac mini with an M2 and 8 GB of memory, 1920x1080 fullscreen, render distance 18, VSync off, and the same 165 mods for both, with Sodium 0.9.2. Shaders are off, except in the Mellow flight. Same world, same spot, same path. "Vulkan" is the game's own Vulkan, which runs through MoltenVK on a Mac. Every fps number is the average of two runs, the second one with Rusty going first. All of them are in [`bench/results.json`](bench/results.json).

Your numbers will be different. Rusty helps the most when the graphics chip is the slow part and a lot of the world is hidden behind something, like in a forest. It helps the least in open or empty places.

## Same picture

Being fast is easy if you leave things out, so every picture here is half and half: Vulkan on the left of the line, Rusty on the right.

<img alt="A forest, the left half drawn by Vulkan and the right half by Rusty" src="art/same-forest.webp" width="100%">

Compared as whole screenshots, 99.95% of the pixels are exactly the same.

<img alt="The same with the Mellow shader pack, the left half drawn by Vulkan and the right half by Rusty" src="art/same-mellow.webp" width="100%">

With the Mellow shader pack it is 99.64%. Waving plants were switched off for this one, because the wind never blows the same way twice.

## Made with AI

> [!IMPORTANT]
> **The idea and the direction of Rusty are mine. The code was written with Claude, an AI made by Anthropic.** That includes the engine, the mod, the logo and this page. I decided what to build, tested it in my own game, and chose what stays. If you would rather not use software written with AI, this is not for you, and that is fine.

## How it skips hidden blocks

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="art/culling-dark.svg">
  <img alt="A camera looks at a hill from the side. The blocks it can see are drawn, the hidden ones are skipped." src="art/culling-light.svg" width="100%">
</picture>

Most of a Minecraft world is behind something else, but it normally gets drawn anyway and then painted over. Rusty lets the graphics chip find that out first:

1. Draw what was visible in the last frame. That is almost always still right.
2. Check everything else against that picture, in small groups of block faces.
3. Draw only the groups that turn out to be visible after all.

Because step 2 looks at the real picture of the current frame, nothing pops in late when you turn around.

The rest of the speed comes from sending each frame to the engine in one go, preparing it on its own CPU core, and talking to Apple's Metal directly instead of translating from Vulkan.

## Install

Rusty is an **alpha**. Keep a backup of worlds you care about.

You need:
- a Mac with Apple silicon
- Minecraft 26.2 with [Fabric](https://fabricmc.net/use/installer/) and Java 25
- [Sodium](https://modrinth.com/mod/sodium) 0.9.2, for now

Then:
1. Download the jar from the [releases page](https://github.com/therealabela/rusty/releases) and put it in your `mods` folder.
2. Start the game and open Options, Video Settings.
3. Set **Graphics API** to **Rusty** and restart.

To go back, pick Vulkan in the same place. If the game ever fails to start on Rusty, the next start uses Vulkan by itself.

## What works and what does not

**Works**
- Everything the game draws: worlds, mobs, items, particles, menus, all three dimensions
- Sodium's chunks, with hidden blocks skipped
- Shader packs through [Vitrail](https://modrinth.com/mod/vitrail). Tested with Mellow
- An on/off switch for every part, in Rusty's own settings. You open them with [Mod Menu](https://modrinth.com/mod/modmenu)

**Not yet**
- Windows, Linux and Intel Macs. Rusty only speaks Metal
- Other shader packs are untested, and so is playing on servers
- Skipping hidden water, glass and clouds is built, but it did not make anything faster, so it starts switched off
- Stutters. Rusty is faster on average, but its longest single frame is often longer than Vulkan's, most of all in the Nether
- It uses about 0.2 GB more memory than Vulkan

**Coming**
- Building chunks in Rust. Today Sodium does that, and one day Rusty should not need it

## Build it

`./build.sh` builds the engine with Cargo and the mod with plain `javac`, no Gradle. For now it only works on my own Mac, because it takes Minecraft and the mods it needs from my launcher's folder. A version that works for everyone is on the list.

`engine/` is the Rust part, `java/` is the thin layer that connects it to the game, and `bench/` is the small mod that measured the numbers above.

## License

[LGPL-3.0](LICENSE). You can use and change Rusty. If you share a changed version, keep it open and say where it came from. The Rust libraries it is built with are listed in [`THIRD-PARTY.txt`](THIRD-PARTY.txt).

Rusty is not made by, or connected to, Mojang, Microsoft, the Rust Foundation, or the makers of Sodium and Vitrail. The word in the logo is set in [Sora](https://github.com/sora-xor/sora-font), under the SIL Open Font License.
