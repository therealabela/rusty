"""The README's banner and its diagram, light and dark: python art/readme.py Sora.ttf"""
import math, sys
from logo import COPPER, CREAM, DARK, OUT, TEAL, TILE, W as MW, H as MH, mark, svg, word

MINT, DEEP = '#8FD4BC', '#348070'
THEMES = {
    'dark': dict(bg=TILE, ink=CREAM, soft='#A9BDB9', accent=TEAL, seen='#17333A', faint='#2C5058'),
    'light': dict(bg='#DFECE7', ink=TILE, soft='#48615F', accent=DEEP, seen='#CDE0D9', faint='#9DBEB4'),
}
FONT = sys.argv[1]


def text(s, x, y, size, color, weight=600, end=None):
    d, w, _ = word(FONT, s, size, weight, 0)
    x = x - w if end == 'right' else x - w / 2 if end == 'middle' else x
    return f'<path transform="translate({x:.1f} {y:.1f})" fill="{color}" d="{d}"/>'


def page(name, w, h, body, label, bg):
    clip = f'<clipPath id="c"><rect width="{w}" height="{h}" rx="16"/></clipPath>'
    (OUT / f'{name}.svg').write_text(svg(w, h, f'{clip}<g clip-path="url(#c)"><rect width="{w}" height="{h}" fill="{bg}"/>{body}</g>', label))


def banner(theme):
    """Mountains, ground and a sun, all cut from the three shapes of the logo."""
    t, u, w, h = THEMES[theme], 84, 1280, 420
    x0, base = w - 10 * u, 4 * u
    at = lambda i: x0 + i * u
    tri = lambda pts, c: '<path d="M' + 'L'.join(f'{x} {y}' for x, y in pts) + f'Z" fill="{c}"/>'
    o = tri([(at(5), u), (at(5), base), (at(2), base)], MINT) + tri([(at(5), u), (at(8), base), (at(5), base)], TEAL)
    o += tri([(at(9), 2 * u), (at(9), base), (at(7), base)], TEAL) + tri([(at(9), 2 * u), (at(11), base), (at(9), base)], DEEP)
    o += f'<path d="M{at(7)} {u}h{u / 2}a{u / 2} {u / 2} 0 0 1 0 {u}h{-u / 2}Z" fill="{COPPER}"/>'
    o += tri([(at(2), base), (at(2), h), (at(1), h)], DARK)
    for i, c in enumerate((COPPER, DARK, COPPER, COPPER, DARK, COPPER, DARK, COPPER)):
        o += f'<rect x="{at(2 + i)}" y="{base}" width="{u + 1}" height="{u}" fill="{c}"/>'
    k, lx, ly = 124 / MH, 64, 100
    d, ww, cap = word(FONT, 'Rusty', 163, 800, -.045)
    o += f'<g transform="translate({lx} {ly}) scale({k:.4f})">{mark()}<path transform="translate({MW + 44} {(MH + cap) / 2:.1f})" fill="{t["ink"]}" d="{d}"/></g>'
    bx = lx + (MW + 44 + ww) * k + 24
    o += f'<rect x="{bx:.1f}" y="{ly + 9}" width="88" height="34" rx="9" fill="none" stroke="{t["accent"]}" stroke-width="2"/>' + text('alpha', bx + 44, ly + 32, 19, t['accent'], end='middle')
    page(f'banner-{theme}', w, h, o, 'Rusty, alpha', t['bg'])


def diagram(theme):
    """A hill seen from the side. What the camera can see is worked out with real sight lines, not drawn by hand."""
    t, u, w, h = THEMES[theme], 40, 1280, 520
    hill = [1, 1, 2, 3, 3, 4, 5, 5, 6, 7, 8, 8, 7, 5, 4, 4, 3, 3, 4, 6, 7, 6, 5]
    col0, rows = 9, h // u
    air = {(20, 11), (21, 11), (21, 10), (22, 11), (27, 12), (28, 12), (28, 11)}
    solid = lambda x, y: 0 <= x - col0 < len(hill) and rows - hill[x - col0] <= y < rows and (x, y) not in air
    ex, ey, seen, ends = 300., 118., set(), []
    for i in range(3000):
        a = math.radians(-12 + i * 92 / 3000); dx, dy, x, y = math.cos(a), math.sin(a), ex, ey
        while x < w and 0 <= y < h:
            x += dx; y += dy
            if solid(int(x // u), int(y // u)):
                seen.add((int(x // u), int(y // u))); break
        ends.append((x, y))
    o = f'<path fill="{t["seen"]}" d="M{ex} {ey}' + ''.join(f'L{x:.0f} {y:.0f}' for x, y in ends[::6]) + 'Z"/>'
    drawn = skipped = 0
    for x in range(col0, col0 + len(hill)):
        for y in range(rows):
            if not solid(x, y): continue
            if (x, y) in seen:
                drawn += 1
                o += f'<rect x="{x * u + 1.5}" y="{y * u + 1.5}" width="{u - 3}" height="{u - 3}" rx="3" fill="{COPPER if solid(x, y - 1) else TEAL}"/>'
            else:
                skipped += 1
                o += f'<rect x="{x * u + 3}" y="{y * u + 3}" width="{u - 6}" height="{u - 6}" rx="2" fill="none" stroke="{t["faint"]}" stroke-width="2"/>'
    o += f'<g transform="translate({ex} {ey}) rotate(30)"><rect x="-46" y="-17" width="38" height="34" rx="7" fill="{COPPER}"/><path d="M-8 -8L10 -18V18L-8 8Z" fill="{DARK}"/></g>'
    o += text('Camera', 236, 66, 24, t['ink'])
    o += ''.join(f'<rect x="{40 + i * 32}" y="{h - 128}" width="26" height="26" rx="3" fill="{c}"/>' for i, c in enumerate((TEAL, COPPER)))
    o += text(f'Drawn: {drawn} blocks', 114, h - 107, 24, t['ink'])
    o += f'<rect x="41" y="{h - 79}" width="24" height="24" rx="2" fill="none" stroke="{t["faint"]}" stroke-width="2"/>' + text(f'Skipped: {skipped} blocks', 114, h - 58, 24, t['ink'])
    page(f'culling-{theme}', w, h, o, f'A camera looks at a hill from the side. The {drawn} blocks it can see are drawn, the {skipped} hidden ones are skipped.', t['bg'])
    return drawn, skipped


if __name__ == '__main__':
    for name in THEMES:
        banner(name)
        diagram(name)
