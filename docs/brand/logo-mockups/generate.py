import math, os, sys
OUT = sys.argv[1]
W, H = 640, 420

def scallop(cx, cy, rx, ry, n, k=0.62, rot=0.0):
    pts = [(cx + rx*math.cos(rot + 2*math.pi*i/n), cy + ry*math.sin(rot + 2*math.pi*i/n)) for i in range(n)]
    d = f"M{pts[0][0]:.1f},{pts[0][1]:.1f} "
    for i in range(n):
        x1, y1 = pts[i]; x2, y2 = pts[(i+1) % n]
        r = math.hypot(x2-x1, y2-y1) * k
        d += f"A{r:.1f},{r:.1f} 0 0 1 {x2:.1f},{y2:.1f} "
    return d + "Z"

def head(cx, cy, s, wool, wool_stroke, face, eye, pupil, patch, strap, sw=6, forelock=True, ears=None):
    """Front-facing lamb head with a pirate eyepatch over the viewer's-left eye."""
    ears = ears or face
    g = []
    g.append(f'<path d="{scallop(cx, cy-14*s, 62*s, 52*s, 13)}" fill="{wool}" stroke="{wool_stroke}" stroke-width="{sw*s:.1f}" stroke-linejoin="round"/>')
    g.append(f'<ellipse cx="{cx-50*s:.1f}" cy="{cy-6*s:.1f}" rx="{24*s:.1f}" ry="{10*s:.1f}" transform="rotate(22 {cx-50*s:.1f} {cy-6*s:.1f})" fill="{ears}"/>')
    g.append(f'<ellipse cx="{cx+50*s:.1f}" cy="{cy-6*s:.1f}" rx="{24*s:.1f}" ry="{10*s:.1f}" transform="rotate(-22 {cx+50*s:.1f} {cy-6*s:.1f})" fill="{ears}"/>')
    # face: soft elongated shield
    fd = (f"M{cx-30*s:.1f},{cy-30*s:.1f} C{cx-32*s:.1f},{cy-52*s:.1f} {cx+32*s:.1f},{cy-52*s:.1f} {cx+30*s:.1f},{cy-30*s:.1f} "
          f"C{cx+30*s:.1f},{cy+10*s:.1f} {cx+22*s:.1f},{cy+44*s:.1f} {cx:.1f},{cy+46*s:.1f} "
          f"C{cx-22*s:.1f},{cy+44*s:.1f} {cx-30*s:.1f},{cy+10*s:.1f} {cx-30*s:.1f},{cy-30*s:.1f} Z")
    g.append(f'<path d="{fd}" fill="{face}"/>')
    if forelock:
        g.append(f'<path d="{scallop(cx, cy-40*s, 26*s, 12*s, 7)}" fill="{wool}" stroke="{wool_stroke}" stroke-width="{sw*s:.1f}" stroke-linejoin="round"/>')
    # right (open) eye
    g.append(f'<circle cx="{cx+13*s:.1f}" cy="{cy-6*s:.1f}" r="{8.5*s:.1f}" fill="{eye}"/>')
    g.append(f'<circle cx="{cx+15*s:.1f}" cy="{cy-5*s:.1f}" r="{4.2*s:.1f}" fill="{pupil}"/>')
    # strap: across the forehead, diagonal
    g.append(f'<path d="M{cx-34*s:.1f},{cy+4*s:.1f} L{cx+30*s:.1f},{cy-34*s:.1f}" stroke="{strap}" stroke-width="{4.5*s:.1f}" stroke-linecap="round"/>')
    # patch
    pd = (f"M{cx-25*s:.1f},{cy-15*s:.1f} C{cx-18*s:.1f},{cy-20*s:.1f} {cx-4*s:.1f},{cy-19*s:.1f} {cx-1*s:.1f},{cy-12*s:.1f} "
          f"C{cx+1*s:.1f},{cy-2*s:.1f} {cx-6*s:.1f},{cy+8*s:.1f} {cx-13*s:.1f},{cy+8*s:.1f} "
          f"C{cx-22*s:.1f},{cy+8*s:.1f} {cx-29*s:.1f},{cy-6*s:.1f} {cx-25*s:.1f},{cy-15*s:.1f} Z")
    g.append(f'<path d="{pd}" fill="{patch}"/>')
    # nose + mouth
    g.append(f'<path d="M{cx-7*s:.1f},{cy+26*s:.1f} Q{cx:.1f},{cy+31*s:.1f} {cx+7*s:.1f},{cy+26*s:.1f}" stroke="{eye}" stroke-width="{3*s:.1f}" fill="none" stroke-linecap="round"/>')
    return "\n".join(g)

def svg(body, bg):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}">\n'
            f'<rect width="{W}" height="{H}" fill="{bg}"/>\n{body}\n</svg>\n')

files = {}

# 1 — Captain Fluff: mono ink + one red accent, stacked
INK, CREAM, RED = "#151515", "#F6F2E2", "#E2382B"
b = []
b.append(f'<g>')
for x in (262, 284, 340, 362):
    b.append(f'<rect x="{x-6}" y="180" width="12" height="44" rx="6" fill="{INK}"/>')
b.append(f'<path d="{scallop(320, 156, 92, 46, 18)}" fill="#FFFFFF" stroke="{INK}" stroke-width="8" stroke-linejoin="round"/>')
b.append(head(258, 118, 0.78, "#FFFFFF", INK, INK, "#FFFFFF", INK, RED, RED, sw=9))
b.append('</g>')
b.append(f'<text x="320" y="322" text-anchor="middle" font-family="Inter Display" font-weight="900" font-size="104" letter-spacing="-3" fill="{INK}">iamb</text>')
b.append(f'<text x="320" y="362" text-anchor="middle" font-family="Inter" font-weight="600" font-size="15" letter-spacing="7" fill="{INK}">EXPAND AND SCALE</text>')
files["1-captain-fluff"] = svg("\n".join(b), CREAM)

# 2 — Jolly Lamb: Jolly-Roger badge, terminal wordmark
NAVY, GOLD, BONE = "#101A26", "#F2B53A", "#F4EEDC"
b = []
cx, cy = 190, 210
b.append(f'<circle cx="{cx}" cy="{cy}" r="118" fill="#18263A" stroke="{GOLD}" stroke-width="5"/>')
b.append(f'<circle cx="{cx}" cy="{cy}" r="106" fill="none" stroke="{GOLD}" stroke-width="1.5" stroke-dasharray="3 7" opacity=".7"/>')
# crossed shepherd's crooks
for sgn in (1, -1):
    b.append(f'<g transform="rotate({sgn*38} {cx} {cy+18})">'
             f'<path d="M{cx},{cy+100} L{cx},{cy-92} a20,20 0 1 {1 if sgn>0 else 0} {sgn*40},0 l0,10" fill="none" stroke="{BONE}" stroke-width="9" stroke-linecap="round"/></g>')
b.append(head(cx, cy+4, 1.05, BONE, NAVY, "#2B2B2B", BONE, "#111", "#0B0B0B", "#0B0B0B", sw=5))
b.append(f'<text x="335" y="232" font-family="JetBrains Mono" font-weight="800" font-size="92" fill="{BONE}">iamb</text>')
b.append(f'<rect x="562" y="170" width="30" height="66" fill="{GOLD}"></rect>')
b.append(f'<text x="339" y="276" font-family="JetBrains Mono" font-weight="500" font-size="17" letter-spacing="2" fill="{GOLD}">$ expand --and scale</text>')
files["2-jolly-lamb"] = svg("\n".join(b), NAVY)

# 3 — Patch dot: multicolour wordmark, the i's dot is the pirate lamb
b = []
cols = ["#FF5E57", "#FFB000", "#14B8A6", "#8FA2FF"]
b.append(f'<text x="320" y="318" text-anchor="middle" font-family="Inter Display" font-weight="800" font-size="230" letter-spacing="-8">'
         f'<tspan fill="{cols[0]}">ı</tspan><tspan fill="{cols[1]}">a</tspan><tspan fill="{cols[2]}">m</tspan><tspan fill="{cols[3]}">b</tspan></text>')
b.append(head(97, 150, 0.72, "#FFFFFF", cols[0], "#3A3A46", "#FFFFFF", "#3A3A46", "#3A3A46", "#3A3A46", sw=9, forelock=False))
files["3-patch-dot"] = svg("\n".join(b), "#FFFFFF")

# 4 — Red Block: emblem tile with extrusion, light wordmark
RED4, BLK = "#DD2A22", "#111111"
b = []
x0, y0, sz, d = 70, 120, 170, 22
b.append(f'<path d="M{x0},{y0} L{x0-d},{y0+d} L{x0-d},{y0+sz+d} L{x0+sz-d},{y0+sz+d} L{x0+sz},{y0+sz} L{x0},{y0+sz} Z" fill="{BLK}"/>')
b.append(f'<rect x="{x0}" y="{y0}" width="{sz}" height="{sz}" fill="{RED4}"/>')
b.append(f'<clipPath id="t"><rect x="{x0}" y="{y0}" width="{sz}" height="{sz}"/></clipPath>')
b.append(f'<g clip-path="url(#t)">{head(x0+sz/2, y0+sz/2+26, 1.3, "#FFFFFF", "#FFFFFF", RED4, "#FFFFFF", BLK, BLK, BLK, sw=0, ears=RED4)}</g>')
b.append(f'<text x="276" y="250" font-family="Inter" font-weight="300" font-size="150" letter-spacing="-2" fill="{BLK}">iamb</text>')
b.append(f'<text x="282" y="296" font-family="Inter" font-weight="400" font-size="32" letter-spacing="1" fill="{BLK}">expand and scale</text>')
files["4-red-block"] = svg("\n".join(b), "#F2F3F2")

# 5 — Sunrise Sailor: profile lamb with tricorn + patch, heavy italic caps
YEL = "#FFC23D"
b = []
b.append(f'<circle cx="150" cy="190" r="96" fill="{YEL}"/>')
lw = 7
# legs
for x in (78, 100, 150, 172):
    b.append(f'<path d="M{x},236 L{x},282" stroke="{BLK}" stroke-width="{lw}" stroke-linecap="round"/>')
# body (wool, outline)
b.append(f'<path d="{scallop(128, 206, 72, 40, 15)}" fill="#FFF8E6" stroke="{BLK}" stroke-width="{lw}" stroke-linejoin="round"/>')
# head in profile (facing right)
b.append(f'<path d="M206,150 C232,146 254,166 256,184 C258,200 244,208 230,206 C210,204 192,192 188,176 C186,162 194,152 206,150 Z" fill="#FFF8E6" stroke="{BLK}" stroke-width="{lw}" stroke-linejoin="round"/>')
b.append(f'<path d="{scallop(204, 152, 22, 13, 7)}" fill="#FFF8E6" stroke="{BLK}" stroke-width="6" stroke-linejoin="round"/>')
# ear hanging back
b.append(f'<path d="M198,172 C186,176 176,186 174,198 C186,196 196,186 200,176 Z" fill="{BLK}" stroke="{BLK}" stroke-width="4" stroke-linejoin="round"/>')
# strap + patch
b.append(f'<path d="M232,170 L196,160" stroke="{BLK}" stroke-width="4" stroke-linecap="round"/>')
b.append(f'<path d="M224,164 C234,160 244,166 242,176 C240,184 228,186 223,180 C219,175 219,167 224,164 Z" fill="{BLK}"/>')
# nostril / mouth
b.append(f'<circle cx="251" cy="186" r="2.6" fill="{BLK}"/>')
b.append(f'<path d="M236,199 q7,3 13,-1" stroke="{BLK}" stroke-width="3" fill="none" stroke-linecap="round"/>')
# tricorn hat, cocked back
b.append(f'<g transform="rotate(-10 210 132)"><path d="M172,146 Q176,118 198,126 Q212,100 226,126 Q248,118 252,146 Q212,134 172,146 Z" fill="{BLK}"/>'
         f'<circle cx="212" cy="124" r="5" fill="{YEL}"/></g>')
b.append(f'<text x="290" y="226" font-family="Inter Display" font-weight="900" font-style="italic" font-size="112" letter-spacing="-4" fill="{BLK}" transform="skewX(-8) translate(30 0)">IAMB</text>')
b.append(f'<defs><linearGradient id="g" x1="0" x2="1"><stop offset="0" stop-color="#1A1A1A"/><stop offset="1" stop-color="#B9B3A6"/></linearGradient></defs>')
b.append(f'<text x="296" y="268" font-family="Inter" font-weight="300" font-size="33" fill="url(#g)">expand and scale</text>')
files["5-sunrise-sailor"] = svg("\n".join(b), "#FFFFFF")

for name, s in files.items():
    open(os.path.join(OUT, name + ".svg"), "w").write(s)
print("\n".join(files))
