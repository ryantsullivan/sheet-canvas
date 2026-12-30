"""Turns `.xls` test workbooks that Excel saved into `.xlsx` fixtures without changing a value.

    python3 tools/from_xls.py OUT_DIR FILE.xls...

IronCalc reads only `.xlsx`. LibreOffice rewrites each file, which carries over the formulas, array
formulas and names, but it also recalculates and rounds. So every formula cell then gets back the
exact value stored in the original, read straight from its records with xlrd. What the fixture
expects is therefore Excel's own result, bit for bit, never LibreOffice's.

Run once when a fixture is added; CI does not need it. Needs soffice and `pip install xlrd==2.0.1`.
"""

import io
import pathlib
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile

import xlrd

MAIN = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
ET.register_namespace("", MAIN)
ET.register_namespace("r", REL)


def column(letters):
    n = 0
    for c in letters:
        n = n * 26 + ord(c) - 64
    return n - 1


def restore(xml, original):
    """Puts the original's values into every formula cell, array members included."""
    root = ET.fromstring(xml)
    inside = set()
    for f in root.iter(f"{{{MAIN}}}f"):
        if f.get("t") == "array":
            ends = re.findall(r"([A-Z]+)(\d+)", f.get("ref"))
            (c0, r0), (c1, r1) = ends[0], ends[-1]
            for r in range(int(r0), int(r1) + 1):
                inside.update((r - 1, c) for c in range(column(c0), column(c1) + 1))
    count = 0
    for cell in root.iter(f"{{{MAIN}}}c"):
        letters, digits = re.fullmatch(r"([A-Z]+)(\d+)", cell.get("r")).groups()
        at = (int(digits) - 1, column(letters))
        formula = cell.find(f"{{{MAIN}}}f")
        if formula is not None and not formula.text:
            # LibreOffice writes a typed-in error such as #N/A as an empty formula.
            cell.remove(formula)
        elif formula is None and at not in inside:
            # LibreOffice drops a typed-in empty string, which Excel does not treat as a blank cell.
            known = at[0] < original.nrows and at[1] < original.ncols
            if known and original.cell(*at).ctype == xlrd.XL_CELL_TEXT and original.cell_value(*at) == "":
                for child in list(cell):
                    cell.remove(child)
                cell.set("t", "str")
                ET.SubElement(cell, f"{{{MAIN}}}v").text = ""
            continue
        for child in list(cell):
            if child is not formula:
                cell.remove(child)
        cell.attrib.pop("t", None)
        known = at[0] < original.nrows and at[1] < original.ncols
        source = original.cell(*at) if known else None
        if source is None or source.ctype in (xlrd.XL_CELL_EMPTY, xlrd.XL_CELL_BLANK):
            continue
        kind, text = {
            xlrd.XL_CELL_TEXT: ("str", source.value),
            xlrd.XL_CELL_NUMBER: (None, repr(source.value)),
            xlrd.XL_CELL_DATE: (None, repr(source.value)),
            xlrd.XL_CELL_BOOLEAN: ("b", str(source.value)),
            xlrd.XL_CELL_ERROR: ("e", xlrd.error_text_from_code.get(source.value)),
        }[source.ctype]
        if kind:
            cell.set("t", kind)
        ET.SubElement(cell, f"{{{MAIN}}}v").text = text
        count += 1
    return ET.tostring(root, encoding="UTF-8", xml_declaration=True), count


def convert(source, converted, out):
    original = xlrd.open_workbook(source, logfile=io.StringIO())
    before = zipfile.ZipFile(converted)
    names = [s.get("name") for s in ET.fromstring(before.read("xl/workbook.xml")).iter(f"{{{MAIN}}}sheet")]
    total = 0
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as after:
        for name in before.namelist():
            data = before.read(name)
            # LibreOffice numbers the sheet parts in workbook order.
            part = re.fullmatch(r"xl/worksheets/sheet(\d+)\.xml", name)
            if part:
                data, count = restore(data, original.sheet_by_name(names[int(part[1]) - 1]))
                total += count
            # A fixed date keeps the output the same from run to run.
            after.writestr(zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0)), data, zipfile.ZIP_DEFLATED)
    print(f"{out.name}: {total} values restored")


def main():
    out, *sources = map(pathlib.Path, sys.argv[1:])
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        command = ["soffice", "--headless", "--convert-to", "xlsx", "--outdir", tmp]
        subprocess.run([*command, *map(str, sources)], check=True, capture_output=True)
        for source in sources:
            convert(source, pathlib.Path(tmp) / f"{source.stem}.xlsx", out / f"{source.stem}.xlsx")


main()
