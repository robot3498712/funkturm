"""Cuts the display font out of the variable Fraunces: python devtools/font.py path/to/fraunces.ttf (needs fonttools)"""
import sys
from pathlib import Path
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

out = Path(__file__).parent.parent / "crates/app/assets/fonts/display.ttf"
font = instancer.instantiateVariableFont(TTFont(sys.argv[1]), dict(opsz=72, wght=900, SOFT=100, WONK=1))
cut = subset.Subsetter(subset.Options(layout_features=["kern", "liga", "mark", "mkmk", "ccmp"], name_IDs=[0, 1, 2, 3, 4, 6, 13, 14]))
cut.populate(unicodes=range(0x20, 0x180))
cut.subset(font)
for record in font["name"].names:
    if record.nameID in (1, 3, 4, 6):
        record.string = "Funkturm-Display" if record.nameID == 6 else "Funkturm Display"
    elif record.nameID == 2:
        record.string = "Regular"
font["OS/2"].usWeightClass = 400
font["OS/2"].fsSelection = font["OS/2"].fsSelection & ~0x21 | 0x40
font["head"].macStyle = 0
font.save(out)
print(out, out.stat().st_size)
