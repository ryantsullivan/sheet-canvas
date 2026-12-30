"""Takes out of `.xlsx` fixtures what the suite does not need and nobody should publish twice:
authors, companies, comments, printer names, add-in panes and links to outside pages. Sheets,
formulas and values are left byte for byte, apart from the references to what was removed.

    python3 tools/clean.py FILE.xlsx...

Run once when a fixture is added. Running it again changes nothing.
"""

import io
import pathlib
import posixpath
import re
import sys
import zipfile

DROP = re.compile(
    r"docProps/(custom\.xml|thumbnail\.\w+)$|customXml/|xl/(webextensions|persons|printerSettings"
    r"|threadedComments|comments)/|xl/comments\d*\.xml$|vmlDrawing\d*\.vml|customProperty\d*\.bin$"
)
PERSONAL = "creator|lastModifiedBy|Company|Manager|title|subject|description|keywords|HyperlinkBase"


def target_of(rels, target):
    """The full name in the archive of a target written in the relationship part `rels`."""
    folder = posixpath.dirname(posixpath.dirname(rels))
    return posixpath.normpath(posixpath.join("/" + folder, target)).lstrip("/")


def clean(data):
    source = zipfile.ZipFile(io.BytesIO(data))
    parts = {name: source.read(name) for name in source.namelist()}
    gone = {name for name in parts if DROP.search(name)}
    lost = {}
    for name in [n for n in parts if n.endswith(".rels") and n not in gone]:
        owner = target_of(name, posixpath.basename(name)[: -len(".rels")])

        def keep(match):
            rel = match[0]
            target = re.search(r'\bTarget="([^"]*)"', rel)[1]
            if 'TargetMode="External"' in rel:
                if "/hyperlink" in rel:
                    return rel.replace(f'"{target}"', '"https://site.example/"')
                return rel
            if target_of(name, target) in gone:
                lost.setdefault(owner, set()).add(re.search(r'\bId="([^"]*)"', rel)[1])
                return ""
            return rel

        parts[name] = re.sub(r"<Relationship\s[^>]*>", keep, parts[name].decode()).encode()
    for owner, ids in lost.items():
        if owner in parts:
            text = parts[owner].decode()
            for id in ids:
                text = re.sub(rf'<(legacyDrawing|customPr)\b[^>]*r:id="{id}"[^>]*/>', "", text)
                text = re.sub(rf'(<pageSetup\b[^>]*?) r:id="{id}"', r"\1", text)
            text = re.sub(r"<customProperties>\s*</customProperties>", "", text)
            parts[owner] = text.encode()
    types = parts["[Content_Types].xml"].decode()
    parts["[Content_Types].xml"] = re.sub(
        r'<Override\b[^>]*PartName="/([^"]*)"[^>]*/>',
        lambda m: "" if m[1] in gone else m[0],
        types,
    ).encode()
    for name in parts:
        if re.match(r"docProps/(app|core)\.xml$", name):
            text = parts[name].decode()
            text = re.sub(rf"<((?:\w+:)?(?:{PERSONAL}))\b([^>]*)>[^<]*</\1>", r"<\1\2></\1>", text)
            parts[name] = text.encode()
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, body in parts.items():
            if name not in gone:
                archive.writestr(zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0)), body, zipfile.ZIP_DEFLATED)
    return out.getvalue()


if __name__ == "__main__":
    for path in map(pathlib.Path, sys.argv[1:]):
        path.write_bytes(clean(path.read_bytes()))
