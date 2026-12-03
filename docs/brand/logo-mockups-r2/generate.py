import math, os, sys
OUT = sys.argv[1]
W, H = 640, 420
INK = "#111214"

def scallop(cx, cy, rx, ry, n, k=0.62, rot=0.0):
    pts = [(cx + rx*math.cos(rot + 2*math.pi*i/n), cy + ry*math.sin(rot + 2*math.pi*i/n)) for i in range(n)]
    d = f"M{pts[0][0]:.1f},{pts[0][1]:.1f} "
    for i in range(n):
        x1, y1 = pts[i]; x2, y2 = pts[(i+1) % n]
        r = math.hypot(x2-x1, y2-y1) * k
        d += f"A{r:.1f},{r:.1f} 0 0 1 {x2:.1f},{y2:.1f} "
    return d + "Z"

def gapped(shapes, fill, bg, gap):
    """Draw shapes with a background-coloured halo, then the fills, so they read as one cut-out piece."""
    halo = "".join(s.replace("/>", f' fill="{bg}" stroke="{bg}" stroke-width="{gap}" stroke-linejoin="round"/>') for s in shapes)
    body = "".join(s.replace("/>", f' fill="{fill}"/>') for s in shapes)
    return halo + body

def sheep_head(hx, hy, s):
    """Silhouette head facing left: wool cap, face, ear. Returns shape list (no fill)."""
    return [
        f'<path d="{scallop(hx+12*s, hy-10*s, 25*s, 22*s, 11)}"/>',
        f'<ellipse cx="{hx-4*s:.1f}" cy="{hy+6*s:.1f}" rx="{21*s:.1f}" ry="{18*s:.1f}" transform="rotate(-25 {hx-4*s:.1f} {hy+6*s:.1f})"/>',
        f'<ellipse cx="{hx-24*s:.1f}" cy="{hy-6*s:.1f}" rx="{13*s:.1f}" ry="{6*s:.1f}" transform="rotate(-18 {hx-24*s:.1f} {hy-6*s:.1f})"/>',
    ]

def sheep_eyes(hx, hy, s, col):
    return (f'<circle cx="{hx-12*s:.1f}" cy="{hy+4*s:.1f}" r="{3*s:.1f}" fill="{col}"/>'
            f'<circle cx="{hx+2*s:.1f}" cy="{hy+4*s:.1f}" r="{3*s:.1f}" fill="{col}"/>')

def legs(cx, top, s, col, length=24):
    return "".join(f'<rect x="{cx+dx*s-4*s:.1f}" y="{top:.1f}" width="{8*s:.1f}" height="{length*s:.1f}" rx="{1.5*s:.1f}" fill="{col}"/>' for dx in (-12, 8))

def bulb_glass(R):
    """Upright bulb glass + neck, centred on the glass circle at the origin."""
    x = 0.527*R
    return (f"M{-x:.1f},{0.85*R:.1f} A{R:.1f},{R:.1f} 0 1 1 {x:.1f},{0.85*R:.1f} "
            f"C{0.42*R:.1f},{1.0*R:.1f} {0.40*R:.1f},{1.15*R:.1f} {0.40*R:.1f},{1.32*R:.1f} "
            f"L{-0.40*R:.1f},{1.32*R:.1f} C{-0.40*R:.1f},{1.15*R:.1f} {-0.42*R:.1f},{1.0*R:.1f} {-x:.1f},{0.85*R:.1f} Z")

def bulb_base(R, col, bg, n=3):
    g = []
    for i in range(n):
        y = 1.38*R + i*0.2*R
        g.append(f'<rect x="{-0.42*R:.1f}" y="{y:.1f}" width="{0.84*R:.1f}" height="{0.14*R:.1f}" rx="{0.07*R:.1f}" fill="{col}"/>')
    yb = 1.38*R + n*0.2*R
    g.append(f'<path d="M{-0.24*R:.1f},{yb:.1f} Q0,{yb+0.22*R:.1f} {0.24*R:.1f},{yb:.1f} Z" fill="{col}"/>')
    return "".join(g)

def rays(cx, cy, r1, r2, col, w, angles):
    return "".join(f'<line x1="{cx+r1*math.cos(math.radians(a)):.1f}" y1="{cy+r1*math.sin(math.radians(a)):.1f}" '
                   f'x2="{cx+r2*math.cos(math.radians(a)):.1f}" y2="{cy+r2*math.sin(math.radians(a)):.1f}" '
                   f'stroke="{col}" stroke-width="{w}" stroke-linecap="round"/>' for a in angles)

def svg(body, bg):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}">\n'
            f'<rect width="{W}" height="{H}" fill="{bg}"/>\n{body}\n</svg>\n')

files = {}

# 1 — Black Sheep: the favourite icon, redrawn clean, stacked
BG1, BLUE = "#EEF5F9", "#2589D6"
cx, cy, s = 334, 118, 1.0
b = [f'<path d="{scallop(cx, cy, 64, 58, 22, k=0.6)}" fill="{INK}"/>', legs(cx, cy+60, s, INK)]
hx, hy = cx-64, cy-10
b.append(gapped(sheep_head(hx, hy, 1.18), INK, BG1, 10))
b.append(sheep_eyes(hx, hy, 1.18, "#FFFFFF"))
b.append(f'<text x="320" y="318" text-anchor="middle" font-family="Inter Display" font-weight="600" font-size="112" letter-spacing="-2" fill="{BLUE}">iamb</text>')
b.append(f'<text x="320" y="356" text-anchor="middle" font-family="Inter" font-weight="500" font-size="15" letter-spacing="7" fill="{INK}">EXPAND AND SCALE</text>')
files["1-black-sheep"] = svg("".join(b), BG1)

# 2 — Wool Bulb: the fleece is the glass, the legs become the screw cap
BG2, YEL, GREY = "#FBF8F1", "#FFC83D", "#2B2D31"
cx, cy, R = 170, 176, 70
b = [rays(cx, cy, R+18, R+36, YEL, 7, [-150, -120, -90, -60, -30])]
b.append(f'<g transform="translate({cx} {cy})"><path d="M{-0.40*R:.1f},{0.8*R:.1f} L{-0.40*R:.1f},{1.32*R:.1f} L{0.40*R:.1f},{1.32*R:.1f} L{0.40*R:.1f},{0.8*R:.1f} Z" fill="{YEL}"/>{bulb_base(R, GREY, BG2)}</g>')
b.append(f'<path d="{scallop(cx, cy, R, R*0.95, 20, k=0.6)}" fill="{YEL}"/>')
hx, hy = cx-60, cy-30
b.append(gapped(sheep_head(hx, hy, 0.95), INK, BG2, 9))
b.append(sheep_eyes(hx, hy, 0.95, "#FFFFFF"))
b.append(f'<text x="290" y="226" font-family="Inter Display" font-weight="900" font-size="118" letter-spacing="-4" fill="{INK}">iamb</text>')
b.append(f'<text x="296" y="268" font-family="Inter" font-weight="400" font-size="26" fill="#6B6A66">expand and scale</text>')
files["2-wool-bulb"] = svg("".join(b), BG2)

# 3 — Idea Head: front-facing face is the bulb, wool cap on top, muzzle is the base
BG3 = "#FFFFFF"
cx, cy, R = 320, 128, 54
b = [rays(cx, cy-4, R+22, R+40, YEL, 7, [-160, -130, -50, -20])]
b.append(f'<ellipse cx="{cx-R-10}" cy="{cy+6}" rx="26" ry="11" transform="rotate(18 {cx-R-10} {cy+6})" fill="{INK}"/>')
b.append(f'<ellipse cx="{cx+R+10}" cy="{cy+6}" rx="26" ry="11" transform="rotate(-18 {cx+R+10} {cy+6})" fill="{INK}"/>')
b.append(f'<g transform="translate({cx} {cy})"><path d="{bulb_glass(R)}" fill="{YEL}"/>{bulb_base(R, INK, BG3)}</g>')
b.append(gapped([f'<path d="{scallop(cx, cy-R+2, 40, 20, 11)}"/>'], INK, BG3, 8))
b.append(f'<circle cx="{cx-17}" cy="{cy+12}" r="6" fill="{INK}"/><circle cx="{cx+17}" cy="{cy+12}" r="6" fill="{INK}"/>')
b.append(f'<path d="M{cx-8},{cy+36} Q{cx},{cy+42} {cx+8},{cy+36}" stroke="{INK}" stroke-width="4" fill="none" stroke-linecap="round"/>')
b.append(f'<text x="320" y="336" text-anchor="middle" font-family="Inter Display" font-weight="800" font-size="96" letter-spacing="-3" fill="{INK}">iamb</text>')
b.append(f'<text x="320" y="370" text-anchor="middle" font-family="Inter" font-weight="500" font-size="14" letter-spacing="6" fill="#8A877F">EXPAND AND SCALE</text>')
files["3-idea-head"] = svg("".join(b), BG3)

# 4 — Bright Black Sheep: the silhouette with a lit bulb for a head
BG4 = "#F4EFE3"
cx, cy, s = 206, 208, 1.0
b = [f'<path d="{scallop(cx, cy, 70, 62, 22, k=0.6)}" fill="{INK}"/>', legs(cx, cy+64, s, INK, 26)]
# bulb head pointing up-left, base tucked into the fleece
hx, hy, R = cx-74, cy-54, 34
base = bulb_base(R, INK, BG4).replace('fill="#111214"', 'fill="#111214" stroke="#F4EFE3" stroke-width="4" paint-order="stroke"')
b.append(f'<g transform="translate({hx} {hy}) rotate(-50)">'
         f'<circle r="{R+16}" fill="{YEL}" opacity=".22"/>{base}'
         f'<path d="{bulb_glass(R)}" fill="{YEL}" stroke="{BG4}" stroke-width="8" paint-order="stroke"/></g>')
b.append(rays(hx, hy, R+24, R+38, YEL, 6, [-150, -115, -80]))
b.append(f'<circle cx="{hx-13}" cy="{hy+2}" r="4.5" fill="{INK}"/><circle cx="{hx+3}" cy="{hy-8}" r="4.5" fill="{INK}"/>')
b.append(f'<text x="306" y="230" font-family="Inter Display" font-weight="700" font-size="120" letter-spacing="-4" fill="{INK}">iamb</text>')
b.append(f'<text x="312" y="272" font-family="Inter" font-weight="500" font-size="16" letter-spacing="5" fill="#8C6A10">EXPAND AND SCALE</text>')
files["4-bright-black-sheep"] = svg("".join(b), BG4)

# 5 — Filament: line-art bulb, the coiled filament draws the sheep, legs are the support wires
BG5, AMB, GLASS = "#12151C", "#FFB547", "#5A6478"
cx, cy, R = 170, 168, 92
pts = []
N = 900
for i in range(N+1):
    t = 2*math.pi*i/N
    ex, ey = cx + 10 + 52*math.cos(t), cy + 8 + 33*math.sin(t)
    pts.append((ex + 8*math.cos(18*t), ey + 8*math.sin(18*t)))
coil = "M" + " L".join(f"{x:.1f},{y:.1f}" for x, y in pts) + "Z"
b = ['<defs><filter id="glow" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="5" result="b"/>'
     '<feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs>']
b.append(f'<circle cx="{cx}" cy="{cy}" r="{R+10}" fill="{AMB}" opacity=".07"/>')
b.append(f'<g transform="translate({cx} {cy})"><path d="{bulb_glass(R)}" fill="none" stroke="{GLASS}" stroke-width="4"/>'
         + "".join(f'<rect x="{-0.42*R:.1f}" y="{1.38*R + i*0.2*R:.1f}" width="{0.84*R:.1f}" height="{0.12*R:.1f}" rx="{0.06*R:.1f}" fill="{GLASS}"/>' for i in range(3)) + '</g>')
g = [f'<path d="{coil}" fill="none" stroke="{AMB}" stroke-width="2.6"/>']
# head: an open oval with ear and eye, on a short neck
g.append(f'<path d="M{cx-34},{cy-12} C{cx-46},{cy-40} {cx-82},{cy-40} {cx-84},{cy-18} C{cx-86},{cy-2} {cx-64},{cy+6} {cx-46},{cy-2}" fill="none" stroke="{AMB}" stroke-width="3.2" stroke-linecap="round"/>')
g.append(f'<path d="M{cx-70},{cy-32} q-14,-6 -22,4" fill="none" stroke="{AMB}" stroke-width="3.2" stroke-linecap="round"/>')
g.append(f'<circle cx="{cx-68}" cy="{cy-18}" r="3" fill="{AMB}"/>')
# legs = support wires down into the neck
for dx in (-10, 28):
    g.append(f'<path d="M{cx+dx},{cy+36} L{cx+dx*0.6:.1f},{cy+1.32*R:.1f}" stroke="{AMB}" stroke-width="3.2" stroke-linecap="round"/>')
b.append(f'<g filter="url(#glow)">{"".join(g)}</g>')
b.append(f'<text x="320" y="214" font-family="Inter Display" font-weight="300" font-size="124" letter-spacing="-2" fill="#F3EEE4">iamb</text>')
b.append(f'<text x="326" y="256" font-family="JetBrains Mono" font-weight="500" font-size="17" letter-spacing="2" fill="{AMB}">expand and scale</text>')
files["5-filament"] = svg("".join(b), BG5)

for name, s_ in files.items():
    open(os.path.join(OUT, name + ".svg"), "w").write(s_)
print(" ".join(files))
