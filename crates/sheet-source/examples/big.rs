//! How long a pivot over a large file takes: `big <file> <group by> <sum>`, from the current folder.

use std::path::Path;
use std::time::Instant;

use sheet_data::pivot::{Field, Measure, Plan};
use sheet_data::{Got, Query, Reads};
use sheet_model::files::{Aggregate, DataColumn, SourceFile};
use sheet_source::{answer, discover, format_of};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, group, sum] = &args[..] else { panic!("big <file> <group by> <sum>") };
    let source = SourceFile {
        path: path.clone(),
        format: format_of(path).expect("a data file"),
        delimiter: None,
        decimal: None,
        skip: None,
        sheet: None,
        other: Default::default(),
    };
    let root = Path::new(".");
    let start = Instant::now();
    let found = discover(root, &source, &[]).unwrap();
    println!("{} rows, types found in {:.2?}", found.rows, start.elapsed());
    let columns = found.columns.iter().map(|(name, column)| DataColumn {
        name: name.clone(),
        from: None,
        kind: column.kind,
        order: column.order,
        format: None,
        other: Default::default(),
    });
    let from = Reads { source: found.source, columns: columns.collect(), empty: Vec::new() };
    let measure = |how| Measure { column: Some(1), how, label: format!("{how:?}"), format: None };
    let plan = Plan {
        reads: vec![group.clone(), sum.clone()],
        rows: vec![Field { column: 0, by: None, label: group.clone(), format: None }],
        columns: vec![],
        values: vec![measure(Aggregate::Sum), measure(Aggregate::Average)],
        filters: vec![],
        totals: true,
        sort: None,
        top: None,
    };
    let start = Instant::now();
    let got = answer(root, &Query::Pivot { from: from.clone(), plan }).got;
    let taken = start.elapsed();
    match got {
        Got::Grid(grid) => println!("{:?}", grid.rows.last()),
        Got::Problem { why, .. } => println!("{why}"),
    }
    println!("pivot in {taken:.2?}");
    let start = Instant::now();
    answer(root, &Query::Rows { from, most: 1000 });
    println!("first rows and a count in {:.2?}", start.elapsed());
}
