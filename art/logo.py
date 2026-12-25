"""Makes every Rusty logo file from numbers: python art/logo.py [Sora.ttf]

The mark is an R made of a round top, a square, and a triangle that is half of that square.
The word is Sora ExtraBold (SIL Open Font License), saved as shapes. Without the font file the word is left alone.
"""
import pathlib, sys
from PIL import Image, ImageDraw

TEAL, DARK, COPPER = '#5DB398', '#A24E34', '#CB7143'
TILE, CREAM = '#102328', '#F3EFE4'
OUT = pathlib.Path(__file__).parent
W, H = 160, 192                      # the mark: top 112 high, square 80 by 80


def mark(colors=(TEAL, DARK, COPPER), gap=0):
    g, r = gap / 2, 56 - gap / 4
    lap = 0 if gap else 1                # touching shapes overlap by a hair, so nothing shines through
    top, square, leg = colors
    return (f'<path fill="{leg}" d="M{80 + g - lap:g} {112 + g - lap:g}L{W - g:g} {H}H{80 + g - lap:g}Z"/>'
            f'<path fill="{square}" d="M0 {112 + g - lap:g}H{80 - g:g}V{H}H0Z"/>'
            f'<path fill="{top}" d="M0 0H{W - r:g}A{r:g} {r:g} 0 0 1 {W - r:g} {112 - g:g}H0Z"/>')


def svg(w, h, body, label='Rusty'):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w:g} {h:g}" role="img" aria-label="{label}">{body}</svg>\n'


def draw(size, tile, radius, share):
    """The icon as pixels: drawn 8 times too big, then shrunk, so the edges are smooth."""
    n = size * 8
    im = Image.new('RGBA', (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    if tile: d.rounded_rectangle((0, 0, n - 1, n - 1), radius * n, fill=tile)
    k = n * share / H
    ox, oy = (n - W * k) / 2, (n - H * k) / 2
    p = lambda x, y: (ox + x * k, oy + y * k)
    d.rectangle((*p(0, 0), *p(104, 112)), fill=TEAL)
    d.ellipse((*p(48, 0), *p(160, 112)), fill=TEAL)
    d.rectangle((*p(0, 112), *p(80, 192)), fill=DARK)
    d.polygon([p(80, 112), p(160, 192), p(80, 192)], fill=COPPER)
    return im.resize((size, size), Image.LANCZOS)


def word(font, text, size, weight, tracking):
    import io, uharfbuzz as hb
    from fontTools.ttLib import TTFont
    from fontTools.varLib.instancer import instantiateVariableFont
    from fontTools.pens.svgPathPen import SVGPathPen
    from fontTools.pens.transformPen import TransformPen
    f = instantiateVariableFont(TTFont(font), {'wght': weight})
    raw = io.BytesIO(); f.save(raw)
    buf = hb.Buffer(); buf.add_str(text); buf.guess_segment_properties()
    hb.shape(hb.Font(hb.Face(raw.getvalue())), buf, {'kern': True, 'liga': False})
    k, x, glyphs = size / f['head'].unitsPerEm, 0, f.getGlyphSet()
    pen = SVGPathPen(glyphs, ntos=lambda v: f'{v:.2f}'.rstrip('0').rstrip('.'))
    for i, p in zip(buf.glyph_infos, buf.glyph_positions):
        glyphs[f.getGlyphName(i.codepoint)].draw(TransformPen(pen, (k, 0, 0, -k, x + p.x_offset * k, 0)))
        x += p.x_advance * k + tracking * size
    return pen.getCommands(), x - tracking * size, f['OS/2'].sCapHeight * k


def main():
    pad = 48
    (OUT / 'mark.svg').write_text(svg(W, H, mark()))
    (OUT / 'icon.svg').write_text(svg(256, 256, f'<rect width="256" height="256" rx="52" fill="{TILE}"/><g transform="translate({pad} 32)">{mark()}</g>'))
    for name, c in (('mark-white', '#FFFFFF'), ('mark-black', '#000000')):
        (OUT / f'{name}.svg').write_text(svg(W, H, mark((c,) * 3, 11)))
    draw(512, TILE, .2, .75).save(OUT / 'icon.png', optimize=True)
    draw(512, TILE, 0, .62).save(OUT / 'avatar.png', optimize=True)      # GitHub rounds it itself
    game = OUT.parent / 'java/resources/assets/rusty'
    game.mkdir(parents=True, exist_ok=True)
    draw(256, TILE, .2, .75).save(game / 'icon.png', optimize=True)
    if len(sys.argv) < 2: return
    d, w, cap = word(sys.argv[1], 'Rusty', 163, 800, -.045)
    tx = W + 44
    base = (H + cap) / 2
    for name, ink in (('logo-dark', CREAM), ('logo-light', TILE)):       # named after the page they sit on
        (OUT / f'{name}.svg').write_text(svg(round(tx + w + 4), H, f'{mark()}<path transform="translate({tx} {base:.1f})" fill="{ink}" d="{d}"/>'))
    line, lw, _ = word(sys.argv[1], 'A graphics engine for Minecraft, written in Rust', 34, 600, -.01)
    k = 1.35
    full = (tx + w) * k
    (OUT / 'social.svg').write_text(svg(1280, 640, f'<rect width="1280" height="640" fill="{TILE}"/><g transform="translate({(1280 - full) / 2:.1f} 142) scale({k})">{mark()}<path transform="translate({tx} {base:.1f})" fill="{CREAM}" d="{d}"/></g><path transform="translate({(1280 - lw) / 2:.1f} 502)" fill="#A9BDB9" d="{line}"/>'))


if __name__ == "__main__":
    main()
