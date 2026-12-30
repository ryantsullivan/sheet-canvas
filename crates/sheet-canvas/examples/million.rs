//! Times the work on a very large workbook, one line for each step: `million [rows] [folder] [each]`.
//!
//! The workbook is made up: a sheet of orders, ten cells to a row, of which four are formulas, and a
//! summary that reads them. 100,000 rows make a million cells. The formulas are fill runs, as Claude and the
//! page write them, or one line for each cell when the last argument is `each`, as an import can leave
//! them. The folder is left behind, for `scripts/million-page.mjs` and for trying the page by hand.
//!
//! Run it in a release build, on a machine that does nothing else.

use std::path::PathBuf;
use std::time::Instant;

use canvas_engine::Persist;
use canvas_engine::yrs::updates::decoder::Decode;
use canvas_engine::yrs::{Doc, ReadTxn, StateVector, Transact, Update};
use serde_json::json;
use sheet_canvas::store::{SheetStore, create};
use sheet_kit::SheetKit;
use sheet_live::export::for_file_with;
use sheet_live::page::{Page, Rect, SheetEdit};
use sheet_live::{Files, Session};
use sheet_model::calc::CellRef;
use sheet_model::cells::SheetCells;
use sheet_model::entry::Locale;
use sheet_model::{CellPos, CellValue};
use sheet_trace::Model;
use sheet_whatif::Job;

const BOOK: &str = "orders.sheet";

fn timed<T>(what: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = work();
    println!("{:>9.1} ms  {what:<44} {:>6} MB", start.elapsed().as_secs_f64() * 1e3, memory());
    out
}

/// What the process holds now, in megabytes. 0 where the system does not say it this way.
fn memory() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));
    line.and_then(|line| line.trim().split(' ').next()?.parse::<u64>().ok()).unwrap_or(0) / 1024
}

/// The formulas of a row of orders, by column.
fn formulas(row: u32) -> [(char, String); 4] {
    [
        ('G', format!("=D{row}*E{row}")),
        ('H', format!("=G{row}*(1-F{row})")),
        ('I', format!("=ROUND(H{row}*TaxRate,2)")),
        ('J', format!("=IF(D{row}>=BigOrder,H{row},0)")),
    ]
}

fn orders(rows: u32, each: bool) -> String {
    let mut out = format!("# sheet: Orders\n# rows: r1..r{}\n# cols: c1..c10\n", rows + 1);
    let heads = ["Date", "Region", "Product", "Units", "Price", "Discount", "Gross", "Net", "Tax"];
    for (col, head) in ('A'..).zip(heads.into_iter().chain(["Big orders"])) {
        out += &format!("{col}1  \"{head}\"  @header\n");
    }
    // A plain generator, so that every run has the same numbers.
    let mut seed = 7u64;
    let mut next = |most: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % most
    };
    for row in 2..=rows + 1 {
        let (month, day) = (1 + next(12), 1 + next(28));
        let region = ["North", "East", "South", "West"][next(4) as usize];
        out += &format!("A{row}  2026-{month:02}-{day:02}  @input\n");
        out += &format!("B{row}  \"{region}\"  @input\n");
        out += &format!("C{row}  \"Product {}\"  @input\n", next(200));
        out += &format!("D{row}  {}  @input fmt:integer\n", 1 + next(60));
        out += &format!("E{row}  {}  @input fmt:currency2\n", (100 + next(20000)) as f64 / 100.0);
        out += &format!("F{row}  {}  @input fmt:percent0\n", next(4) as f64 / 20.0);
        for (col, formula) in formulas(row) {
            let run = match (each, row) {
                (true, _) => String::new(),
                (false, 2) => format!(" fill:{col}2:{col}{}", rows + 1),
                (false, _) => continue,
            };
            out += &format!("{col}{row}  {formula}  @calc fmt:currency2{run}\n");
        }
    }
    out
}

fn summary(rows: u32) -> String {
    let last = rows + 1;
    let mut out = "# sheet: Summary\n# rows: r1..r12\n# cols: c1..c3\n".to_string();
    out += "A1  \"Tax rate\"  @label\nB1  0.08  @input fmt:percent1\n";
    out += "A2  \"A big order, in units\"  @label\nB2  40  @input fmt:integer\n";
    out += &format!("A4  \"Net\"  @label\nB4  =SUM(Orders!H2:H{last})  @output fmt:currency0\n");
    out += &format!("A5  \"Tax\"  @label\nB5  =SUM(Orders!I2:I{last})  @output fmt:currency0\n");
    out += "A6  \"With tax\"  @label\nB6  =B4+B5  @output fmt:currency0\n";
    for (row, region) in (7..).zip(["North", "East", "South", "West"]) {
        out += &format!("A{row}  \"{region}\"  @label\n");
        out += &format!(
            "B{row}  =SUMIFS(Orders!H$2:H${last},Orders!B$2:B${last},A{row})  @calc fmt:currency0\n"
        );
    }
    out += &format!("A11  \"Big orders\"  @label\nB11  =SUM(Orders!J2:J{last})  @output\n");
    out
}

fn typed(row: u32, col: u32, input: &str) -> Vec<SheetEdit> {
    let edit = json!([{ "type": "set", "cells": [{ "row": row, "col": col, "input": input }] }]);
    serde_json::from_value(edit).expect("the grid's own shape")
}

fn view(page: &Page, sheet: &str, top: u32) {
    let rect: Rect =
        serde_json::from_value(json!({"top": top, "left": 1, "bottom": top + 63, "right": 16}))
            .expect("the grid's own shape");
    page.views(sheet, rect);
}

fn session() -> Session {
    Session::new("bench", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()))
}

fn job(page: &mut Page, what: &str, job: Result<Job, sheet_live::Refused>) {
    let mut job = job.expect("it can be worked out");
    let start = Instant::now();
    let mut steps = 0;
    let mut longest = 0.0f64;
    loop {
        let one = Instant::now();
        let answer = job.step(page.session()).expect("it can be worked out");
        longest = longest.max(one.elapsed().as_secs_f64() * 1e3);
        steps += 1;
        if answer.is_some() {
            break;
        }
    }
    let ms = start.elapsed().as_secs_f64() * 1e3;
    println!("{ms:>9.1} ms  {what}: {steps} steps, the longest {longest:.0} ms");
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let rows: u32 = args.next().map_or(Ok(100_000), |rows| rows.parse())?;
    let root = PathBuf::from(args.next().unwrap_or_else(|| "out/million".into()));
    let each = args.next().is_some_and(|each| each == "each");
    if root.join(BOOK).exists() {
        std::fs::remove_dir_all(root.join(BOOK))?;
    }

    let mut files = Files::default();
    let book = json!({
        "version": 1,
        "name": "Orders",
        "sheets": [{ "id": "summary" }, { "id": "orders" }],
        "names": [
            { "name": "TaxRate", "ref": "Summary!$B$1" },
            { "name": "BigOrder", "ref": "Summary!$B$2" },
        ],
        "watched": ["Summary!B6"],
    });
    files.book = book.as_object().cloned().unwrap_or_default();
    files.sheets.insert("orders".into(), SheetCells::read(&orders(rows, each)).0);
    files.sheets.insert("summary".into(), SheetCells::read(&summary(rows)).0);
    let way = if each { "a line for each formula" } else { "fill runs" };
    println!("{} cells, {way}", u64::from(rows) * 10);

    println!("-- the engine");
    timed("make the folder", || create(&root.join(BOOK), files))?;
    let store = SheetStore::new(root.clone());
    let doc = Doc::new();
    timed("read the folder into the document", || store.load(BOOK, &doc))?;
    let mut engine = session();
    timed("take in the document and calculate", || engine.sync(&doc));
    let whole = timed("write the document for a page", || {
        doc.transact().encode_state_as_update_v1(&StateVector::default())
    });
    println!("              the document is {} MB", whole.len() >> 20);

    println!("-- a page, in this process");
    let mut page =
        Page::new(session(), Locale { year: 2026, day_first: false, decimal_comma: false }, 5);
    timed("take in the document and calculate", || page.receive(&whole)).expect("it reads");
    timed("say what is on the sheet", || page.sheet("orders"));
    timed("show 64 rows at the top", || view(&page, "orders", 1));
    timed("show 64 rows at the end", || view(&page, "orders", rows - 64));
    let column: Rect = serde_json::from_value(
        json!({"top": 1, "left": 8, "bottom": sheet_model::MAX_ROWS, "right": 8}),
    )?;
    timed("sum up a selected column", || page.summary("orders", &[column]));
    for (what, sheet, row, col, input) in [
        ("type a number that three formulas read", "orders", 500, 4, "12"),
        ("type another", "orders", 501, 4, "13"),
        ("type a word in an empty cell", "orders", 500, 12, "note"),
        ("type a formula", "orders", 500, 13, "=H500*2"),
        ("type a rate that 100,000 formulas read", "summary", 1, 2, "9%"),
    ] {
        timed(what, || page.apply(sheet, typed(row, col, input))).expect("it is allowed");
        let sent = page.send().expect("something changed");
        doc.transact_mut().apply_update(Update::decode_v1(&sent)?)?;
        timed("    the engine takes it in", || engine.sync(&doc));
        timed("    and saves it", || store.save(BOOK, &doc))?;
    }
    timed("take the last step back", || page.undo());
    let insert = json!([{ "type": "insert", "axis": "row", "at": 600, "count": 1 }]);
    let insert: Vec<SheetEdit> = serde_json::from_value(insert)?;
    timed("put a row in", || page.apply("orders", insert)).expect("it is allowed");

    println!("-- what if");
    let output = page.session().cell_key("summary", CellPos::new(6, 2));
    let input = page.session().cell_key("summary", CellPos::new(1, 2));
    let CellValue::Number(now) =
        page.session().value_at(CellRef { sheet: 0, cell: CellPos::new(6, 2) })
    else {
        anyhow::bail!("the summary shows no number");
    };
    let goal =
        timed("begin a goal seek", || Job::goal(page.session(), &output, now * 1.05, &input));
    job(&mut page, "goal seek", goal);
    let rank = timed("begin to rank inputs", || Job::rank(page.session(), &output, 0.1));
    job(&mut page, "rank inputs", rank);

    println!("-- export");
    let model = timed("read the formulas", || {
        Model::with_results(engine.book(), engine.kit(), engine.results(), |at| engine.value_at(at))
    });
    timed("audit", || sheet_trace::audit(&model, Default::default()));
    let native = sheet_export::native_pivots(&model);
    let ready = timed("get it ready for a file", || for_file_with(&engine, &native));
    let model =
        Model::with_results(&ready.book, engine.kit(), ready.results, |at| engine.value_at(at));
    let export = timed("map it to Excel", || {
        sheet_export::workbook_with(&model, true, &engine.cases(), &native)
    });
    let bytes = timed("write the .xlsx", || sheet_export::write_xlsx(&export.book));
    println!("              the file is {} MB", bytes?.len() >> 20);
    Ok(())
}
