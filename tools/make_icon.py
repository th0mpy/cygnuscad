"""Draws the icon of the program from tools/icon.scad and writes
resources/icons/cygnus.icns. Small sizes get thicker lines and lose the fine detail.

python3 tools/make_icon.py path/to/cygnus-cli
"""
import json, math, os, re, subprocess, sys, tempfile

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
logo = f"{root}/tools/icon.scad"
folder = tempfile.mkdtemp()

# The values as OpenSCAD itself works them out.
source = open(logo).read()
start = source.index("color(sky)")
NAMES = "line star flare glow dust mist swan seed sky deep violet blue rays white unit outline".split()
ASK = """
r = rands(0, 1, 90 * 5, seed);
echo(str("CLOUDS=", [for (i = [0:89]) [mix(-42, 42, r[5 * i]), mix(-26, 26, r[5 * i + 1] * 0.5 + r[5 * i + 2] * 0.5), mix(5, 14, r[5 * i + 4]), r[5 * i + 3]]]));
echo(str("DUST=", [for (i = [0:1:dust - 1]) rands(0, 1, 4, seed * 100 + i)]));
echo(str("STARS=", [for (s = [middle, head, neck, tail, left, right]) [at(s), s[1]]]));
"""
with open(f"{folder}/ask.scad", "w") as f:
    f.write(source[:start] + ASK + "".join(f'echo(str("{n}=", {n}));\n' for n in NAMES))
subprocess.run([sys.argv[1], "-o", f"{folder}/a.echo", f"{folder}/ask.scad"], check=True, capture_output=True)
v = {}
for name, value in re.findall(r'ECHO: "(\w+)=(.*)"', open(f"{folder}/a.echo").read()):
    v[name] = value if value.startswith("#") else json.loads(value)
middle, head, neck, tail, left, right = v["STARS"]


def ghost():
    """The edge of light that is the swan, as paths."""
    paths = []
    for i in range(1, 15):
        with open(f"{folder}/g.scad", "w") as f:
            f.write(source[:start] + f"n = 14; i = {i}; difference() {{ offset(0.5 * (1 - i / n)) polygon(outline); translate([0, -i * 0.42]) offset(-i * 0.1) polygon(outline); }}")
        subprocess.run([sys.argv[1], "-o", f"{folder}/g.svg", f"{folder}/g.scad"], check=True, capture_output=True)
        paths += re.findall(r'\bd="([^"]+)"', open(f"{folder}/g.svg").read())
    return paths


def draw(size, paths):
    # What changes with the size: line, star, glow, flare, and how much of the plate the stars fill.
    line, star, glow, flare, zoom = (
        (0.42, 1.0, 6, 11, 1.0) if size >= 256 else (0.75, 1.35, 5, 8, 1.03) if size >= 128
        else (1.5, 2.3, 3.6, 4, 1.08) if size >= 64 else (3.2, 3.7, 1.9, 0, 1.12) if size >= 32 else (5, 5, 0, 0, 1.12))
    margin = 0 if size < 32 else 100 * (1024 / 824 - 1) / 2
    full = 100 + 2 * margin
    out, defs = [], []

    def light(x, y, r, color, strength):
        name = f"g{len(defs)}"
        stops = "".join(f'<stop offset="{t / 12:.3f}" stop-color="{color}" stop-opacity="{1 - math.exp(-strength * (1 - t / 12) ** 2):.4f}"/>' for t in range(13))
        defs.append(f'<radialGradient id="{name}" gradientUnits="userSpaceOnUse" cx="{x:.2f}" cy="{-y:.2f}" r="{r:.2f}">{stops}</radialGradient>')
        out.append(f'<circle cx="{x:.2f}" cy="{-y:.2f}" r="{r:.2f}" fill="url(#{name})"/>')

    def ray(x, y, length, width, up, color, alpha):
        a, b = (0, 1) if up else (1, 0)
        points = [(t / 10 * length, width * (1 - abs(t / 10)) ** 2) for t in range(-10, 11)]
        points += [(p, -q) for p, q in reversed(points)]
        out.append(f'<polygon points="{" ".join(f"{x + a * p + b * q:.3f},{-y + b * p + a * q:.3f}" for p, q in points)}" fill="{color}" fill-opacity="{alpha}"/>')

    if size >= 64:
        for x, y, r, kind in v["CLOUDS"]:
            dark = kind < 0.35
            light(x, y, r, v["sky"] if dark else v["violet"] if kind > 0.8 else v["deep"], 0.5 if dark else v["mist"] * 0.55)
        for d in paths:
            out.append(f'<path d="{d}" fill="{v["blue"]}" fill-opacity="{v["swan"] * 0.11 * 1.15:.4f}" fill-rule="evenodd"/>')
    else:
        light(0, 0, 46, v["deep"], 0.9)
    if size >= 256:
        for x, y, r, a in v["DUST"]:
            x, y = (x - 0.5) * 92, (y - 0.5) * 92
            corner = math.hypot(max(0, abs(x) - 27.5), max(0, abs(y) - 27.5))
            if corner < 21:
                out.append(f'<circle cx="{x:.2f}" cy="{-y:.2f}" r="{0.1 + r ** 4 * 0.2:.3f}" fill="{v["rays"]}" fill-opacity="{0.15 + a ** 3 * 0.75:.2f}"/>')
    d = "".join(f"M{a[0][0]:.2f} {-a[0][1]:.2f}L{b[0][0]:.2f} {-b[0][1]:.2f}" for a, b in ((tail, head), (left, middle), (middle, right)))
    stroke = lambda w, c, a: out.append(f'<path d="{d}" stroke="{c}" stroke-width="{w:.2f}" stroke-opacity="{a}" stroke-linecap="round" fill="none"/>')
    if size >= 32:
        for i in range(1, 9):
            stroke(line * (1 + i * 0.7), v["blue"], 0.055)
    stroke(line, v["rays"], 0.9)
    for (x, y), s in (head, neck, tail, left, right, middle):
        if size < 32 and s == neck[1]:
            continue
        r = star * s
        if glow:
            light(x, y, r * glow, v["blue"], 1.3)
        if flare:
            ray(x, y, r * flare, r * 0.22, False, v["rays"], 0.6)
            ray(x, y, r * flare * 0.45, r * 0.35, False, v["white"], 0.95)
            ray(x, y, r * flare * 0.5, r * 0.25, True, v["white"], 0.95)
        out.append(f'<circle cx="{x:.2f}" cy="{-y:.2f}" r="{r:.2f}" fill="{v["white"]}"/>')
    # A thin edge of light keeps the dark plate visible on a dark desktop.
    edge = "" if size < 32 else '<rect x="-49.7" y="-49.7" width="99.4" height="99.4" rx="22.2" fill="none" stroke="#8fb0ff" stroke-opacity=".22" stroke-width=".35"/>'
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="{-full / 2:.3f} {-full / 2:.3f} {full:.3f} {full:.3f}">'
            f'<defs>{"".join(defs)}<clipPath id="plate"><rect x="-50" y="-50" width="100" height="100" rx="22.5"/></clipPath></defs>'
            f'<g clip-path="url(#plate)"><rect x="-50" y="-50" width="100" height="100" fill="{v["sky"]}"/><g transform="scale({zoom})">{"".join(out)}</g></g>{edge}</svg>')


paths = ghost()
icons = f"{folder}/icon.iconset"
os.makedirs(icons)
for size in (16, 32, 64, 128, 256, 512, 1024):
    open(f"{folder}/{size}.svg", "w").write(draw(size, paths))
    subprocess.run(["sips", "-s", "format", "png", f"{folder}/{size}.svg", "--out", f"{folder}/{size}.png"], check=True, capture_output=True)
for size in (16, 32, 128, 256, 512):
    for scale, name in ((1, ""), (2, "@2x")):
        data = open(f"{folder}/{size * scale}.png", "rb").read()
        open(f"{icons}/icon_{size}x{size}{name}.png", "wb").write(data)
subprocess.run(["iconutil", "-c", "icns", icons, "-o", f"{root}/resources/icons/cygnus.icns"], check=True)
open(f"{root}/design/icon.png", "wb").write(open(f"{folder}/1024.png", "rb").read())
print(folder)
