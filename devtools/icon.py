"""Draws the logo, a radio tower with a disco ball strutting on a record, and the icon, the same
tower with nothing that blurs at 16 pixels. Needs Pillow and Chrome or Edge."""
import math
import shutil
import subprocess
import tempfile
from pathlib import Path
from PIL import Image

out = Path(__file__).parent.parent / "crates/app/assets"
rings = "".join(f'<circle cx="54" cy="54" r="{r}" fill="{c}"/>' for r, c in [
    (54, "#210830"), (48, "#47104F"), (41, "#8A1A67"), (34, "#BC276B"), (27, "#E8573F"), (19.5, "#FFB23B")])


def lattice(a, b, c, d, steps):
    """A tapering piece of tower from the edge a-b to the edge c-d."""
    at = lambda p, q, t: (p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t)
    path = ""
    for i in range(steps):
        t, u = (i / steps) ** 1.1, ((i + 1) / steps) ** 1.1
        l, r, m, n = at(a, c, t), at(b, d, t), at(a, c, u), at(b, d, u)
        path += f"M{l[0]:.2f},{l[1]:.2f}L{n[0]:.2f},{n[1]:.2f}M{r[0]:.2f},{r[1]:.2f}L{m[0]:.2f},{m[1]:.2f}"
    shape = "M" + "L".join(f"{x},{y}" for x, y in (a, b, d, c)) + "Z"
    return (f'<path d="{shape}" fill="#FFE9C9" stroke="#2A0A24" stroke-width="3" stroke-linejoin="round"/>'
            f'<path d="{path}" stroke="#2A0A24" stroke-width="1.3" fill="none"/>'
            f'<path d="{shape}" fill="none" stroke="#2A0A24" stroke-width="1.6" stroke-linejoin="round"/>')


# Toe to the right, ankle at 0,0.
boot = ('<g transform="translate({x} {y}) rotate({turn}) scale({flip} 1)" stroke="#2A0A24" stroke-width="1.3" stroke-linejoin="round">'
        '<path d="M-6,8L-5,15H-0.5L0.5,11.5L6,12.5V15H17.5C19,15 19,10.5 17.5,9.5L4,6Z" fill="#FFC13B"/>'
        '<path d="M-5.4,-9H5.4C5,-4 5.6,-1 8.4,1.2C11.6,3.6 15.6,4.2 17.8,6.6C19,8 18.6,10 17.2,10H8C5,10 3.6,8 .6,8H-5.6C-7,4 -5.6,-2 -5.4,-9Z" fill="#E3204F"/>'
        '<path d="M2.2,-6.4C2,-2 3.4,1.6 6.4,3.8" fill="none" stroke="#FFE9C9" stroke-width="1.5" stroke-linecap="round"/>'
        '<path d="M-6.4,-10.6H6.4V-7.4H-6.4Z" fill="#FFC13B"/></g>')
ball = '<circle cx="54" cy="21" r="10.4" fill="#2A0A24"/>'
for row in range(-4, 4):
    top, bottom = (9.2 * math.sin(math.pi / 2 * k / 4) for k in (row, row + 1))
    middle = (top + bottom) / 2
    half = math.sqrt(9.2 ** 2 - middle ** 2)
    for col in range(-4, 4):
        left, right = (half * math.sin(math.pi / 2 * k / 4) for k in (col, col + 1))
        color = ["#FFE9C9", "#FFC13B", "#FF8FB8", "#E8573F", "#BC276B"][(row * 7 + col * 3 + (row * col) % 4) % 5]
        ball += (f'<rect x="{54 + left + .28:.2f}" y="{21 + top + .28:.2f}" width="{max(.2, right - left - .56):.2f}" '
                 f'height="{max(.2, bottom - top - .56):.2f}" rx=".3" fill="{color}"/>')
ball += '<path d="M47.6,12.4L48.6,15.4L51.6,16.4L48.6,17.4L47.6,20.4L46.6,17.4L43.6,16.4L46.6,15.4Z" fill="#FFF"/>'
waves = "".join(f'<path d="M{54 + s * r * .77:.2f},{21 - r * .64:.2f}A{r},{r} 0 0 {int(s > 0)} {54 + s * r * .77:.2f},{21 + r * .64:.2f}" '
                f'fill="none" stroke="#FFE9C9" stroke-width="3" stroke-linecap="round"/>' for s in (-1, 1) for r in (16, 23))
record = "".join(f'<ellipse cx="54" cy="{y}" rx="{x}" ry="{h}" fill="{c}"/>' for y, x, h, c in [
    (94, 39, 9.5, "#2A0A24"), (91, 39, 9.5, "#FFC13B"), (91, 37, 8.6, "#2A0A24"), (91, 32, 7.3, "#5B1A4C"),
    (91, 29, 6.5, "#2A0A24"), (91, 14, 3.2, "#E8573F"), (91, 2.4, .8, "#FFE9C9")])
svg = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 108 108"><clipPath id="z"><circle cx="54" cy="54" r="54"/></clipPath>'
       f'<g clip-path="url(#z)">{rings}{record}{waves}'
       + lattice((55, 49), (62, 47), (72.5, 74), (79.5, 70), 4) + lattice((46, 48), (54, 49), (37, 80), (45.5, 80), 4)
       + boot.format(x=41, y=82, turn=0, flip=-1) + boot.format(x=78, y=74, turn=-24, flip=1)
       + lattice((50.5, 30), (57.5, 30), (45.5, 47), (62.5, 47), 3)
       + '<rect x="42" y="44.5" width="24" height="6" rx="3" fill="#FFC13B" stroke="#2A0A24" stroke-width="1.5"/>'
       + ball + '</g></svg>')
(out / "logo.svg").write_text(svg, encoding="utf-8", newline="\n")

icon = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 96"><linearGradient id="g" x1="0" y1="0" x2="0" y2="1">'
        '<stop offset="0" stop-color="#FFB23B"/><stop offset="1" stop-color="#FF3F86"/></linearGradient>'
        '<rect width="96" height="96" rx="22" fill="url(#g)"/>'
        '<path d="M48,30L22,86M48,30L74,86M35,64H61" stroke="#2B0A3D" stroke-width="12" stroke-linecap="round" fill="none"/>'
        '<circle cx="48" cy="25" r="16" fill="#FFF0D6"/></svg>')
browser = next(b for b in [shutil.which("chrome"), r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                           r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"] if b and Path(b).exists())
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
    folder = Path(folder)
    (folder / "icon.html").write_text(f"<style>body{{margin:0}}svg{{width:512px;display:block}}</style>{icon}", encoding="utf-8")
    subprocess.run([browser, "--headless", f"--user-data-dir={folder / 'profile'}", "--default-background-color=00000000", "--window-size=512,512",
                    f"--screenshot={folder / 'icon.png'}", (folder / "icon.html").as_uri()], check=True, capture_output=True, timeout=40)
    image = Image.open(folder / "icon.png").convert("RGBA")
    image.load()
image.resize((256, 256), Image.LANCZOS).save(out / "icon.png")
# Title bar and taskbar at 100 to 200 %, then Explorer.
sizes = (16, 20, 24, 28, 30, 32, 36, 40, 48, 64, 128, 256)
image.save(out / "icon.ico", sizes=[(s, s) for s in sizes], append_images=[image.resize((s, s), Image.LANCZOS) for s in sizes])
