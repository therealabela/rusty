"""The side-by-side clip: python art/clip.py Sora.ttf vulkan.mov rusty.mov. Both films are cropped to the same part of the
screen and lined up on the view. The fps labels are the game's own counter, cut out of the film and made bigger."""
import subprocess, sys
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from logo import OUT

FONT, FPS, SECS = sys.argv[1], 15, 8
CROP, PILL = (420, 190, 1284, 890), (282, 64, 402, 102)      # the world without the game's labels, and the fps counter
SIDE = (636, 515)


def film(path):
    raw = subprocess.run(['ffmpeg', '-v', 'error', '-i', path, '-vf', f'fps={FPS}', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'], stdout=subprocess.PIPE, check=True).stdout
    return np.frombuffer(raw, np.uint8).reshape(-1, 1080, 1920, 3)


def lined_up(a, b):
    """The shift, in frames, that makes both films look in the same direction."""
    small = lambda f: f[:, 420:890:10, 420:1284:10].astype(np.int16)
    a, b = small(a), small(b)
    cost = {s: np.mean([np.abs(a[i] - b[i + s]).mean() for i in range(45, 105, 6)]) for s in range(-20, 21)}
    best = min(cost, key=cost.get)
    print('shift', best, 'difference', round(float(cost[best]), 1), 'without', round(float(cost[0]), 1))
    return best


def side(frame, name, font):
    im = Image.fromarray(frame)
    out = im.crop(CROP).resize(SIDE, Image.LANCZOS).convert('RGBA')
    tag = Image.new('RGBA', SIDE)
    d = ImageDraw.Draw(tag)
    d.rounded_rectangle((16, 16, 252, 126), 12, fill=(16, 35, 40, 235))
    d.text((34, 24), name, font=font, fill='#F3EFE4')
    out = Image.alpha_composite(out, tag)
    out.paste(im.crop(PILL).resize((200, 63), Image.LANCZOS), (34, 58))
    return out.convert('RGB')


a, b = film(sys.argv[2]), film(sys.argv[3])
s = lined_up(a, b)
first = max(30, 30 - s)
font = ImageFont.truetype(FONT, 25); font.set_variation_by_axes([700])
frames = []
for i in range(first, min(first + FPS * SECS, len(a), len(b) - s)):
    f = Image.new('RGB', (SIDE[0] * 2 + 8, SIDE[1]), '#102328')
    f.paste(side(a[i], 'Vulkan', font), (0, 0)); f.paste(side(b[i + s], 'Rusty', font), (SIDE[0] + 8, 0))
    frames.append(f)
frames[len(frames) // 2].save(OUT.parent / 'build/clip-check.png')
frames[0].save(OUT / 'vulkan-vs-rusty.webp', save_all=True, append_images=frames[1:], duration=round(1000 / FPS), loop=0, quality=52, method=4)
print(len(frames), 'frames', round((OUT / 'vulkan-vs-rusty.webp').stat().st_size / 1e6, 1), 'MB')
