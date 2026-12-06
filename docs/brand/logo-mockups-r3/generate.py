import math, os, sys
OUT = sys.argv[1]
W, H = 640, 420
INK, YEL, CREAM, WARM = "#111214", "#FFC83D", "#F4EFE3", "#FBF8F1"

def scallop(cx, cy, rx, ry, n, k=0.6, rot=0.0):
    pts = [(cx + rx*math.cos(rot + 2*math.pi*i/n), cy + ry*math.sin(rot + 2*math.pi*i/n)) for i in range(n)]
    d = f"M{pts[0][0]:.1f},{pts[0][1]:.1f} "
    for i in range(n):
        x1, y1 = pts[i]; x2, y2 = pts[(i+1) % n]
        r = math.hypot(x2-x1, y2-y1) * k
        d += f"A{r:.1f},{r:.1f} 0 0 1 {x2:.1f},{y2:.1f} "
    return d + "Z"

def rays(r1, r2, col, w, angles):
    return "".join(f'<line x1="{r1*math.cos(math.radians(a)):.1f}" y1="{r1*math.sin(math.radians(a)):.1f}" '
                   f'x2="{r2*math.cos(math.radians(a)):.1f}" y2="{r2*math.sin(math.radians(a)):.1f}" '
                   f'stroke="{col}" stroke-width="{w:.1f}" stroke-linecap="round"/>' for a in angles)

def smooth_glass(R):
    x = 0.527*R
    return (f"M{-x:.1f},{0.85*R:.1f} A{R:.1f},{R:.1f} 0 1 1 {x:.1f},{0.85*R:.1f} "
            f"C{0.42*R:.1f},{1.0*R:.1f} {0.40*R:.1f},{1.15*R:.1f} {0.40*R:.1f},{1.32*R:.1f} "
            f"L{-0.40*R:.1f},{1.32*R:.1f} C{-0.40*R:.1f},{1.15*R:.1f} {-0.42*R:.1f},{1.0*R:.1f} {-x:.1f},{0.85*R:.1f} Z")

def base(R, col, bars=4, halo=None, tip=True, w=0.92):
    extra = f' stroke="{halo}" stroke-width="{0.06*R:.1f}" paint-order="stroke"' if halo else ""
    g = [f'<rect x="{-w/2*R:.1f}" y="{(1.38+i*0.19)*R:.1f}" width="{w*R:.1f}" height="{0.13*R:.1f}" rx="{0.065*R:.1f}" fill="{col}"{extra}/>' for i in range(bars)]
    yb = (1.38 + bars*0.19)*R
    if tip:
        g.append(f'<path d="M{-0.26*R:.1f},{yb:.1f} Q0,{yb+0.24*R:.1f} {0.26*R:.1f},{yb:.1f} Z" fill="{col}"{extra}/>')
    return "".join(g)

def face(R, col, dy=0.0, smile=True):
    g = (f'<circle cx="{-0.36*R:.1f}" cy="{(dy-0.06)*R:.1f}" r="{0.105*R:.1f}" fill="{col}"/>'
         f'<circle cx="{0.36*R:.1f}" cy="{(dy-0.06)*R:.1f}" r="{0.105*R:.1f}" fill="{col}"/>')
    if smile:
        g += (f'<path d="M{-0.19*R:.1f},{(dy+0.34)*R:.1f} Q0,{(dy+0.5)*R:.1f} {0.19*R:.1f},{(dy+0.34)*R:.1f}" '
              f'stroke="{col}" stroke-width="{0.075*R:.1f}" fill="none" stroke-linecap="round"/>')
    return g

def ears(R, col):
    return "".join(f'<ellipse cx="{sg*1.12*R:.1f}" cy="{-0.02*R:.1f}" rx="{0.36*R:.1f}" ry="{0.15*R:.1f}" '
                   f'transform="rotate({-sg*-20} {sg*1.12*R:.1f} {-0.02*R:.1f})" fill="{col}"/>' for sg in (-1, 1))

def wool_bulb(R, yel=YEL, ink=INK, bg=WARM, with_rays=True, with_ears=False, tuft=False, bars=4, with_face=True, glow=False, tip=True, face_col=None):
    """Scalloped (woolly) bulb with a face, centred on the glass at the origin."""
    g = []
    if glow:
        g.append(f'<circle r="{1.45*R:.1f}" fill="{yel}" opacity=".14"/>')
    if with_rays:
        g.append(rays(1.24*R, 1.5*R, yel, 0.1*R, [-125, -90, -55] if with_ears else [-150, -120, -90, -60, -30]))
    if with_ears:
        g.append(ears(R, ink))
    g.append(f'<path d="M{-0.44*R:.1f},{0.7*R:.1f} C{-0.42*R:.1f},{1.0*R:.1f} {-0.42*R:.1f},{1.1*R:.1f} {-0.42*R:.1f},{1.34*R:.1f} '
             f'L{0.42*R:.1f},{1.34*R:.1f} C{0.42*R:.1f},{1.1*R:.1f} {0.42*R:.1f},{1.0*R:.1f} {0.44*R:.1f},{0.7*R:.1f} Z" fill="{yel}"/>')
    g.append(f'<path d="{scallop(0, 0, R, R, 22)}" fill="{yel}"/>')
    g.append(base(R, ink, bars, tip=tip))
    if tuft:
        d = scallop(0, -0.92*R, 0.5*R, 0.26*R, 9)
        g.append(f'<path d="{d}" fill="{bg}" stroke="{bg}" stroke-width="{0.14*R:.1f}" stroke-linejoin="round"/><path d="{d}" fill="{ink}"/>')
    if with_face:
        g.append(face(R, face_col or ink, dy=0.05))
    return "".join(g)

def legs(cx, top, s, col, length=26):
    return "".join(f'<rect x="{cx+dx*s-4*s:.1f}" y="{top:.1f}" width="{8*s:.1f}" height="{length*s:.1f}" rx="{1.5*s:.1f}" fill="{col}"/>' for dx in (-12, 8))

def bright_sheep(s=1.0, bg=CREAM, ink=INK, yel=YEL, woolly=False, with_rays=True):
    """Black fleece with a lit bulb for a head. Origin at fleece centre."""
    R = 40*s
    hx, hy = -78*s, -56*s
    g = [f'<path d="{scallop(0, 0, 72*s, 64*s, 22)}" fill="{ink}"/>', legs(0, 66*s, s, ink)]
    glass = (f'<path d="{scallop(0, 0, R, R, 18)}" fill="{yel}" stroke="{bg}" stroke-width="{8*s:.1f}" paint-order="stroke" stroke-linejoin="round"/>'
             if woolly else f'<path d="{smooth_glass(R)}" fill="{yel}" stroke="{bg}" stroke-width="{8*s:.1f}" paint-order="stroke"/>')
    neck = (f'<path d="M{-0.42*R:.1f},{0.7*R:.1f} L{-0.42*R:.1f},{1.34*R:.1f} L{0.42*R:.1f},{1.34*R:.1f} L{0.42*R:.1f},{0.7*R:.1f} Z" fill="{yel}" stroke="{bg}" stroke-width="{8*s:.1f}" paint-order="stroke"/>' if woolly else "")
    g.append(f'<g transform="translate({hx:.1f} {hy:.1f})"><circle r="{R+16*s:.1f}" fill="{yel}" opacity=".22"/>'
             f'<g transform="rotate(-50)">{base(R, ink, 3, halo=bg, w=0.84)}{neck}{glass}</g>'
             + (rays(R+24*s, R+38*s, yel, 6*s, [-150, -115, -80]) if with_rays else "")
             + f'<g transform="rotate(-12)">{face(R, ink, dy=-0.02)}</g></g>')
    return "".join(g)

def svg(body, bg, defs=""):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}">\n{defs}'
            f'<rect width="{W}" height="{H}" fill="{bg}"/>\n{body}\n</svg>\n')

def word(x, y, size, weight, fill, anchor="start", ls=-4):
    return f'<text x="{x}" y="{y}" text-anchor="{anchor}" font-family="Inter Display" font-weight="{weight}" font-size="{size}" letter-spacing="{ls}" fill="{fill}">iamb</text>'

files = {}

# 1 — Wool Bulb Smile: your edit, cleaned up
b = [f'<g transform="translate(160 160)">{wool_bulb(74)}</g>',
     word(292, 226, 122, 900, INK),
     f'<text x="298" y="270" font-family="Inter" font-weight="400" font-size="27" fill="#6B6A66">expand and scale</text>']
files["1-wool-bulb-smile"] = svg("".join(b), WARM)

# 2 — Wool Bulb Lamb: same bulb, with ears and a forelock so it reads as a lamb
b = [f'<g transform="translate(170 166)">{wool_bulb(70, with_ears=True, tuft=True)}</g>',
     word(310, 226, 122, 900, INK),
     f'<text x="316" y="270" font-family="Inter" font-weight="400" font-size="27" fill="#6B6A66">expand and scale</text>']
files["2-wool-bulb-lamb"] = svg("".join(b), WARM)

# 3 — Bright Black Sheep v2: bigger bulb head, level smiling face
b = [f'<g transform="translate(212 216)">{bright_sheep(1.0)}</g>',
     word(312, 232, 120, 700, INK),
     f'<text x="318" y="274" font-family="Inter" font-weight="500" font-size="16" letter-spacing="5" fill="#8C6A10">EXPAND AND SCALE</text>']
files["3-bright-black-sheep"] = svg("".join(b), CREAM)

# 4 — Plugged In: front view, the wool bulb screws into the black fleece
cx = 320
b = [f'<path d="{scallop(cx, 230, 74, 36, 20)}" fill="{INK}"/>']
b += [f'<rect x="{cx+dx-5}" y="262" width="10" height="26" rx="2" fill="{INK}"/>' for dx in (-22, 22)]
b.append(f'<g transform="translate({cx} 100)">{wool_bulb(52, bg="#FFFFFF", with_ears=True, bars=2, tip=False)}</g>')
b.append(f'<path d="{scallop(cx, 230, 74, 36, 20)}" fill="{INK}" clip-path="inset(12% 0 0 0)"/>')
b.append(word(320, 368, 78, 800, INK, "middle", -3))
b.append(f'<text x="320" y="397" text-anchor="middle" font-family="Inter" font-weight="500" font-size="13" letter-spacing="6" fill="#8A877F">EXPAND AND SCALE</text>')
files["4-plugged-in"] = svg("".join(b), "#FFFFFF")

# 5 — Lamp i: wordmark only, the dot of the i is the wool bulb and the stem is its socket
X0, BASE, FS = 96, 310, 200
sx = X0 + 8 + 20  # centre of the i stem (measured: ink 8..48 at 200px)
top = BASE - 104
R = 40
b = [f'<text x="{X0}" y="{BASE}" font-family="Inter Display" font-weight="900" font-size="{FS}" letter-spacing="-6" fill="{INK}">ıamb</text>']
gy = top - 12 - 1.34*R
b.append(f'<g transform="translate({sx} {gy:.1f})">{rays(1.3*R, 1.62*R, YEL, 0.13*R, [-150, -120, -90, -60, -30])}'
         f'<path d="M{-0.42*R:.1f},{0.7*R:.1f} L{-0.42*R:.1f},{1.34*R:.1f} L{0.42*R:.1f},{1.34*R:.1f} L{0.42*R:.1f},{0.7*R:.1f} Z" fill="{YEL}"/>'
         f'<path d="{scallop(0, 0, R, R, 16)}" fill="{YEL}"/>{face(R, INK, dy=0.05)}</g>')
b.append(f'<text x="{X0+8}" y="{BASE+48}" font-family="Inter" font-weight="500" font-size="18" letter-spacing="9" fill="#6B6A66">EXPAND AND SCALE</text>')
files["5-lamp-i"] = svg("".join(b), WARM)

# 6 — Icon test: both marks as app icons, plus small sizes
def tile(x, y, sz, bg, inner):
    return f'<g transform="translate({x} {y})"><rect width="{sz}" height="{sz}" rx="{sz*0.225:.1f}" fill="{bg}"/>{inner}</g>'
b = []
b.append(tile(40, 50, 170, INK, f'<g transform="translate(85 72)">{wool_bulb(44, bg=INK, ink="#F4EFE3", bars=3, face_col=INK)}</g>'))
b.append(tile(235, 50, 170, YEL, f'<g transform="translate(85 72)">{wool_bulb(44, yel="#FFFFFF", bg=YEL, bars=3, with_ears=True)}</g>'))
b.append(tile(430, 50, 170, CREAM, f'<g transform="translate(110 104) scale(.66)">{bright_sheep(1.0)}</g>'))
for i, sz in enumerate((64, 40, 24, 16)):
    x = 40 + [0, 84, 144, 188][i]
    R = sz*0.26
    inner = f'<g transform="translate({sz/2} {sz*0.42:.1f})">{wool_bulb(R, bg=INK, ink="#F4EFE3", bars=3, with_rays=sz >= 40, with_face=sz >= 24, face_col=INK)}</g>'
    b.append(tile(x, 262 + (64-sz), sz, INK, inner))
b.append(f'<text x="40" y="356" font-family="Inter" font-weight="500" font-size="13" fill="#77746C">64 · 40 · 24 · 16 px</text>')
b.append(word(330, 322, 92, 800, INK, ls=-3))
b.append(f'<text x="334" y="356" font-family="Inter" font-weight="500" font-size="13" letter-spacing="5" fill="#77746C">EXPAND AND SCALE</text>')
files["6-icon-test"] = svg("".join(b), "#ECE9E2")

for name, s_ in files.items():
    open(os.path.join(OUT, name + ".svg"), "w").write(s_)
print(" ".join(files))
