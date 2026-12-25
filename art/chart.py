"""The fps chart, light and dark, drawn from bench/results.json: python art/chart.py Sora.ttf"""
import json, sys
from logo import COPPER, OUT, svg
sys.argv = sys.argv[:2]
from readme import THEMES, text

BAR = {'dark': (COPPER, '#6B8488'), 'light': ('#B85A32', '#6F8782')}
W, LEFT, FULL = 1280, 392, 640          # bars start at LEFT; FULL is how long the longest one is


def main():
    data = json.loads((OUT.parent / 'bench/results.json').read_text())
    rows = sorted(data['scenes'], key=lambda s: -s['rusty']['fps'] / s['vulkan']['fps'])
    most = max(s['rusty']['fps'] / s['vulkan']['fps'] for s in rows)
    h = 146 + len(rows) * 92 + 14
    for theme, t in THEMES.items():
        rusty, vulkan = BAR[theme]
        o = f'<rect width="{W}" height="{h}" rx="16" fill="{t["bg"]}"/>'
        o += text('Frames per second in the same spot, higher is better', 48, 62, 26, t['ink'])
        o += text('The numbers are fps. The bars show how many times the fps of Vulkan that is, so compare them within one place.', 48, 94, 17, t['soft'], 400)
        for i, s in enumerate(rows):
            y, ratio = 134 + i * 92, s['rusty']['fps'] / s['vulkan']['fps']
            o += text(s['name'], 48, y + 25, 22, t['ink']) + text(s['note'], 48, y + 51, 16, t['soft'], 400)
            for k, (who, color, times) in enumerate((('Rusty', rusty, ratio), ('Vulkan', vulkan, 1))):
                by, bw = y + 4 + k * 28, FULL * times / most
                o += text(who, LEFT - 12, by + 18, 16, t['soft'], 600 if k == 0 else 400, end='right')
                o += f'<path fill="{color}" d="M{LEFT} {by}h{bw - 4:.1f}a4 4 0 0 1 4 4v16a4 4 0 0 1 -4 4h{-(bw - 4):.1f}Z"/>'
                o += text(f'{s[who.lower()]["fps"]:,.0f}', LEFT + bw + 10, by + 19, 19 if k == 0 else 17, t['ink'] if k == 0 else t['soft'], 600 if k == 0 else 400)
            o += text(f'{ratio:.2f}x', W - 48, y + 42, 30, t['ink'], 700, end='right')
        names = '. '.join(f'{s["name"]}: Rusty {s["rusty"]["fps"]:.0f}, Vulkan {s["vulkan"]["fps"]:.0f}' for s in rows)
        (OUT / f'fps-{theme}.svg').write_text(svg(W, h, o, f'Frames per second. {names}.'))


main()
