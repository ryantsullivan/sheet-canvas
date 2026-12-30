#!/usr/bin/env python3
"""Check a written .xlsx the way other programs will read it.

    fidelity.py [--own-values] <file.xlsx> <work dir>

The values IronCalc calculated sit beside the workbook, in <file>.json. The workbook must hold
exactly those values, with its names, tables and charts. Then every calculated value is taken out
of a copy, LibreOffice calculates the copy from nothing, and its values must be the same. A PDF of
the workbook is left in the work dir for a look. LibreOffice works out PivotTables again as well,
from the cells of their source, so their numbers are checked too.

With --own-values there is no such .json, and the values saved in the file itself are what
LibreOffice has to come to. That is for a file from the `export` tool.
"""

import datetime
import json
import math
import pathlib
import re
import subprocess
import sys
import zipfile
from xml.etree import ElementTree

import openpyxl
from openpyxl.utils import get_column_letter, range_boundaries
from openpyxl.utils.datetime import to_excel

# The errors the file format has names for. Excel stores a newer one as #VALUE!.
ERRORS = {"#NULL!", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#N/A"}
# Functions the LibreOffice in the CI image is too old to have. Cells that use them are counted and
# printed, never dropped quietly.
NOT_IN_LIBREOFFICE = re.compile(r"\b(XLOOKUP|LET)\(")
# LibreOffice sums in a different order, so the last digits may differ.
CLOSE = 1e-12
# LibreOffice works a PivotTable out again when it opens the file, with words of its own.
PEOPLE = "xl/persons/person.xml"
PIVOT_WORDS = {"(empty)": "(blank)", "Total Result": "Total"}


def fail(message):
    print(f"fidelity: {message}", file=sys.stderr)
    sys.exit(1)


def plain(value):
    """A cell value as the expectations write it."""
    if isinstance(value, (datetime.datetime, datetime.date, datetime.time)):
        return to_excel(value)
    return "" if value is None else value


def same(got, want, tolerance):
    if isinstance(want, dict):
        return got == (want["error"] if want["error"] in ERRORS else "#VALUE!")
    if tolerance and isinstance(want, bool) and not isinstance(got, bool):
        return got == int(want)  # LibreOffice saves a true or false in a styled cell as 1 or 0.
    if isinstance(want, bool) or isinstance(got, bool):
        return got is want
    if isinstance(want, str) or isinstance(got, str):
        return got == want
    return math.isclose(got, want, rel_tol=tolerance, abs_tol=tolerance)


def cells_of(area):
    left, top, right, bottom = range_boundaries(area)
    return [[f"{get_column_letter(c)}{r}" for c in range(left, right + 1)] for r in range(top, bottom + 1)]


def compare_pivots(book, expect, pivot_labels):
    """The cells of PivotTables that LibreOffice worked out as we did."""
    compared = 0
    for name, sheet in expect["sheets"].items():
        for pivot, area in sheet["pivots"].items():
            # It has no names for the fields of rows, and calls them what their columns are called.
            labels = pivot_labels[name, pivot]
            places = cells_of(area)
            left, top, right, bottom = range_boundaries(area)
            rows = [
                [plain(c.value) for c in row]
                for row in book[name].iter_rows(top, bottom + 1, left, right)
            ]
            # Above several values it has a row of its own, and it shows an outer group only once.
            has_own = "Data" in rows[0]
            rows = rows[1:] if has_own else rows[:-1]
            for y, line in enumerate(places):
                for x, at in enumerate(line):
                    want = sheet["cells"].get(at, {"value": ""})["value"]
                    got = rows[y][x]
                    if isinstance(got, str):
                        got = PIVOT_WORDS.get(got, got).rstrip(" ")
                    if got == "" and x == 0 and y > 0:
                        got = rows[y - 1][x]
                    if x == 0:
                        rows[y][x] = got
                    if got == "" and want == 0:
                        got = 0  # An empty group, which Excel is told to show as zero.
                    if isinstance(want, str) and not isinstance(got, str):
                        got = str(got)  # The header of a column, which is always text here.
                    compared += 1
                    if not same(got, want, CLOSE) and not (y == 0 and x < labels):
                        fail(f"{pivot} at {name}!{at}: LibreOffice has {got!r}, we have {want!r}")
    return compared


def check_tables(book):
    """Hold each table against its cells. Excel repairs a table that says something else than they do, and
    neither the Office schemas nor LibreOffice notice."""
    for sheet in book:
        for table in sheet.tables.values():
            left, top, right, bottom = range_boundaries(table.ref)
            if len(table.tableColumns) != right - left + 1:
                fail(f"the table {table.name} has {len(table.tableColumns)} columns, but not its range")
            for at, column in enumerate(table.tableColumns, left):
                header = sheet.cell(top, at).value
                if header != column.name:
                    fail(f"{table.name}: the header {header!r} is the column {column.name!r}")
                if not table.totalsRowCount:
                    continue
                cell = sheet.cell(bottom, at)
                total = getattr(cell.value, "text", cell.value)
                where = f"{table.name}[{column.name}], {sheet.title}!{cell.coordinate}"
                if isinstance(total, str) and not total.startswith("=") and cell.data_type != "e":
                    good = column.totalsRowLabel == total and column.totalsRowFunction is None
                elif total is None or cell.data_type != "f":
                    # A plain number among the totals is what Excel repairs.
                    good = total is None and not (column.totalsRowLabel or column.totalsRowFunction)
                elif column.totalsRowFunction == "custom":
                    good = "=" + (column.totalsRowFormula.attr_text or "") == total
                else:
                    good = column.totalsRowFunction and total.startswith("=SUBTOTAL(")
                if not good:
                    fail(f"{where}: the table does not say what its total holds: {total!r}")


def check_threads(path):
    """Hold threaded comments against the notes beside them and the people. Excel drops or repairs those
    that don't belong together, and neither the Office schemas nor LibreOffice notice."""
    checked = 0
    with zipfile.ZipFile(path) as package:
        parts = set(package.namelist())
        read = lambda name: ElementTree.fromstring(package.read(name))
        people = {p.get("id") for p in read(PEOPLE)} if PEOPLE in parts else set()
        for name in sorted(parts):
            if not re.fullmatch(r"xl/worksheets/_rels/sheet\d+\.xml\.rels", name):
                continue
            links = {link.get("Type").rsplit("/")[-1]: link.get("Target") for link in read(name)}
            if "threadedComment" not in links:
                continue
            notes = read(links["comments"].replace("..", "xl", 1))
            authors = [author.text for author in notes[0]]
            beside = {note.get("ref"): authors[int(note.get("authorId"))] for note in notes[1]}
            first, seen = {}, set()
            for own in read(links["threadedComment"].replace("..", "xl", 1)):
                at, id_, parent = own.get("ref"), own.get("id"), own.get("parentId")
                if own.get("personId") not in people or id_ in seen:
                    fail(f"{name}: the comment on {at} has no person or no id of its own")
                seen.add(id_)
                if parent != first.setdefault(at, id_) and (parent or first[at] != id_):
                    fail(f"{name}: a second thread on {at}")
                checked += 1
            if beside != {at: f"tc={id_}" for at, id_ in first.items()}:
                fail(f"{name}: the notes {beside} are not those of the threads {first}")
    return checked


def compare(book, expect, tolerance, who, skip=None, others=()):
    """The number of cells compared, without `others`; stops at the first sheet with differences."""
    compared = 0
    for name, sheet in expect["sheets"].items():
        wrong = []
        for at, cell in sheet["cells"].items():
            if (name, at) in others or skip and (name, at) in skip:
                continue
            got = plain(book[name][at].value)
            if skip and got == "#NAME?" and cell["value"] != got:
                skip[name, at] = "function that a cell it reads uses"
                continue
            compared += 1
            if not same(got, cell["value"], tolerance):
                wrong.append(f"  {name}!{at}: {who} has {got!r}, IronCalc has {cell['value']!r}")
        if wrong:
            fail(f"{len(wrong)} values differ:\n" + "\n".join(wrong[:40]))
    return compared


def without_values(source, target):
    """A copy of the workbook in which no formula has a calculated value."""
    taken = 0
    with zipfile.ZipFile(source) as old, zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as new:
        for name in old.namelist():
            data = old.read(name)
            if name.startswith("xl/worksheets/sheet"):
                text, n = re.subn(r"(</f>)<v>[^<]*</v>", r"\1", data.decode())
                taken += n
                data = text.encode()
            new.writestr(name, data)
    return taken


def convert(source, to, folder):
    subprocess.run(
        ["soffice", "--headless", "--convert-to", to, "--outdir", str(folder), str(source)],
        check=True,
        capture_output=True,
        timeout=300,
    )


def own_values(path):
    """What the file says of itself, in the shape of the .json beside others."""
    values = openpyxl.load_workbook(path, data_only=True)
    sheets = {}
    for sheet in openpyxl.load_workbook(path):
        cells = {}
        for row in sheet.iter_rows():
            for cell in row:
                formula = cell.data_type == "f"
                if cell.value is not None:
                    value = plain(values[sheet.title][cell.coordinate].value)
                    cells[cell.coordinate] = {"value": value, "formula": formula}
        sheets[sheet.title] = {
            "cells": cells,
            "tables": list(sheet.tables),
            "charts": len(sheet._charts),
            "pivots": {pivot.name: pivot.location.ref for pivot in sheet._pivots},
        }
    return {"names": [], "sheets": sheets}


def main():
    args = sys.argv[1:]
    own = args[:1] == ["--own-values"]
    if len(args) != 2 + own:
        fail("usage: fidelity.py [--own-values] <file.xlsx> <work dir>")
    path, work = map(pathlib.Path, args[own:])
    expect = own_values(path) if own else json.loads(path.with_suffix(".json").read_text())
    work.mkdir(parents=True, exist_ok=True)

    with zipfile.ZipFile(path) as package:
        if bad := package.testzip():
            fail(f"{bad} is damaged in the package")
        if package.namelist()[0] != "[Content_Types].xml":
            fail("[Content_Types].xml is not the first part")

    book = openpyxl.load_workbook(path)
    if book.sheetnames != list(expect["sheets"]):
        fail(f"the sheets are {book.sheetnames}, expected {list(expect['sheets'])}")
    if missing := set(expect["names"]) - set(book.defined_names).union(*(s.defined_names for s in book)):
        fail(f"these names are missing: {sorted(missing)}")
    check_tables(book)
    comments = check_threads(path)
    if comments != expect.get("comments", comments):
        fail(f"{comments} comments, expected {expect['comments']}")
    skip = {}
    worked_out, labels = set(), {}
    for name, sheet in expect["sheets"].items():
        if sorted(book[name].tables) != sorted(sheet["tables"]):
            fail(f"{name} has the tables {list(book[name].tables)}, expected {sheet['tables']}")
        if len(book[name]._charts) != sheet["charts"]:
            fail(f"{name} has {len(book[name]._charts)} charts, expected {sheet['charts']}")
        pivots = {pivot.name: pivot.location.ref for pivot in book[name]._pivots}
        labels |= {(name, one.name): one.location.firstDataCol for one in book[name]._pivots}
        if pivots != sheet["pivots"]:
            fail(f"{name} has the PivotTables {pivots}, expected {sheet['pivots']}")
        for at, cell in sheet["cells"].items():
            formula = getattr(book[name][at].value, "text", book[name][at].value)
            if cell["formula"] != (book[name][at].data_type == "f"):
                fail(f"{name}!{at} holds {formula!r}; is it a formula: {cell['formula']}")
            if cell["formula"] and (found := NOT_IN_LIBREOFFICE.search(formula)):
                skip[name, at] = found[1]
        worked_out.update((name, at) for area in pivots.values() for row in cells_of(area) for at in row)

    held = compare(openpyxl.load_workbook(path, data_only=True), expect, 0.0, "the file")

    bare = work / "bare" / path.name
    bare.parent.mkdir(exist_ok=True)
    taken = without_values(path, bare)
    formulas = sum(c["formula"] for s in expect["sheets"].values() for c in s["cells"].values())
    if taken != formulas:
        fail(f"took the values out of {taken} formulas, expected {formulas}")
    convert(bare, "xlsx", work)
    again = openpyxl.load_workbook(work / path.name, data_only=True)
    counted = compare(again, expect, CLOSE, "LibreOffice", skip, worked_out)
    counted += compare_pivots(again, expect, labels)
    convert(path, "pdf", work)

    print(f"fidelity: {path.name}: {held} values held, {counted} the same in LibreOffice, {comments} comments")
    for (name, at), function in skip.items():
        print(f"  not compared: {name}!{at}, LibreOffice has no {function} here")


if __name__ == "__main__":
    main()
