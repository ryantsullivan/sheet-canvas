//! Times a driver model: `cargo run --release -p canvas-calc --example bench`.
//!
//! Each block is 20 columns of a monthly model, chained along its row and to the row above, with an
//! IF every few columns and a total, so an edit at the top moves everything below it.

use std::time::Instant;

use canvas_calc::{Calc, Cell, Edit, Input, Sheet, Workbook};

fn letter(col: u32) -> char {
    char::from(b'A' + (col - 1) as u8)
}

fn model(rows: u32) -> Workbook {
    let mut cells: Vec<(u32, u32, Input)> =
        (1..=20).map(|col| (1, col, Input::Number(f64::from(col)))).collect();
    for row in 2..=rows {
        cells.push((row, 1, Input::Number(f64::from(row))));
        for col in 2..=20 {
            let (here, left) = (letter(col), letter(col - 1));
            let formula = match col {
                20 => format!("=SUM(A{row}:S{row})"),
                c if c % 5 == 0 => format!("=IF({left}{row}>10,{left}{row}*0.5,{left}{row}+1)"),
                _ => format!("={left}{row}*0.4+{here}{}*0.5", row - 1),
            };
            cells.push((row, col, Input::Formula(formula)));
        }
    }
    let sheets = vec![Sheet { name: "Model".into(), cells, ..Sheet::default() }];
    Workbook { sheets, ..Workbook::default() }
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

fn median(mut run: impl FnMut(u32) -> f64) -> f64 {
    let mut times: Vec<f64> = (0..9).map(&mut run).collect();
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

fn main() {
    println!("formulas   load ms   edit ms   preview ms   first trace ms   next trace ms");
    for rows in [51, 501, 5001] {
        let book = model(rows);
        let start = Instant::now();
        let mut calc = Calc::load(&book).expect("loads");
        calc.recalculate().expect("computes");
        let load = ms(start);
        let top = Cell::new(0, 2, 1);
        let edit = |n: u32| [Edit { cell: top, input: Input::Number(f64::from(n) * 7.5) }];
        let mut moved = 0;
        let change = median(|n| {
            let start = Instant::now();
            calc.set_cells(&edit(n + 1)).expect("edits");
            moved = calc.recalculate().expect("computes").changed.len();
            ms(start)
        });
        let preview = median(|n| {
            let start = Instant::now();
            calc.preview(&edit(n + 100)).expect("previews");
            ms(start)
        });
        let trace = |calc: &Calc| {
            let start = Instant::now();
            assert!(!calc.dependents(top).is_empty());
            ms(start)
        };
        let (first, next) = (trace(&calc), trace(&calc));
        println!(
            "{:>8} {load:>9.1} {change:>9.1} {preview:>12.1} {first:>16.2} {next:>15.3}   ({moved} cells moved)",
            (rows - 1) * 19
        );
    }
}
