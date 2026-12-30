"""Builds fonts/sheet-figures.woff2: Inter's tabular digits as a tiny font of their own.

A canvas cannot turn on a font feature, so columns of numbers drawn with Inter would not line up: its
default digits have different widths. This takes the digits 0-9 in their tabular form (`tnum`) from the
Inter file that @canvas/design ships and makes them the font's only glyphs. The grid lists this font
before Inter, so digits come from here and every other character from Inter.

Run by hand when Inter changes; the result is committed. Needs `pip install fonttools brotli`.

    python3 grid/scripts/build-figures.py <inter-latin-wght-normal.woff2> grid/fonts/sheet-figures.woff2
"""

import sys

from fontTools import subset
from fontTools.ttLib import TTFont

NAME = "Sheet Figures"
DIGITS = range(0x30, 0x3A)


def main(source: str, target: str) -> None:
    font = TTFont(source)
    tabular = {}
    for lookup_feature in font["GSUB"].table.FeatureList.FeatureRecord:
        if lookup_feature.FeatureTag != "tnum":
            continue
        for index in lookup_feature.Feature.LookupListIndex:
            for table in font["GSUB"].table.LookupList.Lookup[index].SubTable:
                tabular.update(getattr(getattr(table, "ExtSubTable", table), "mapping", {}))
    for table in font["cmap"].tables:
        for code in DIGITS:
            if code in table.cmap:
                table.cmap[code] = tabular.get(table.cmap[code], table.cmap[code])

    options = subset.Options(layout_features=[], flavor="woff2", notdef_outline=True)
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=DIGITS)
    subsetter.subset(font)

    for record in font["name"].names:
        if record.nameID in (1, 4, 16):
            record.string = NAME
        elif record.nameID == 6:
            record.string = NAME.replace(" ", "")

    widths = {font["hmtx"][glyph][0] for glyph in font.getBestCmap().values()}
    if len(widths) != 1:
        raise SystemExit(f"The digits do not share one width: {sorted(widths)}")
    font.flavor = "woff2"
    font.save(target)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
