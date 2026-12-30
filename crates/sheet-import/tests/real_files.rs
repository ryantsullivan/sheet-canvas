//! The workbooks that Excel calculated, from the conformance suite: every one is read, and what
//! differs from Excel is known.

mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// Cells that differ and are not in the suite's list, which counts some of them in other ways: a
/// SUBTOTAL of filtered rows, a field that is two cells, and the number of an error that is ours.
const OTHERS: usize = 21;

fn fixtures(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            fixtures(&path, out);
        } else if path.extension().is_some_and(|own| own == "xlsx" || own == "xlsm") {
            out.push(path);
        }
    }
}

/// `Sheet 1!B2` as `sheet-1!b2`, so that a sheet's name and its id are the same.
fn plain(place: &str) -> String {
    let (sheet, cell) = place.rsplit_once('!').unwrap();
    let words = sheet.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
    format!("{}!{cell}", words.collect::<Vec<_>>().join("-")).to_lowercase()
}

#[test]
fn real_workbooks_are_read_and_calculate_as_in_excel() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
    let known: Value =
        serde_json::from_slice(&std::fs::read(root.join("known.json")).unwrap()).unwrap();
    let mut expected: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (file, cells) in
        known.as_array().unwrap().iter().flat_map(|one| one["cells"].as_object().unwrap())
    {
        expected
            .entry(file)
            .or_default()
            .extend(cells.as_object().unwrap().keys().map(|at| plain(at)));
    }

    let mut paths = Vec::new();
    fixtures(&root.join("fixtures"), &mut paths);
    paths.sort();
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let read = || {
        let (mut same, mut others) = (0, Vec::new());
        loop {
            let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(path) = paths.get(at) else { return (same, others) };
            let name = path.strip_prefix(root.join("fixtures")).unwrap().display().to_string();
            let import = support::import(&std::fs::read(path).unwrap());
            let import = import.unwrap_or_else(|why| panic!("{name}: {why}")).with_pivots();
            let files = support::files(&import.book);
            assert_eq!(support::problems(&files), Vec::<String>::new(), "{name}");
            let live = support::open(&files);
            let compared = support::compare(&import, &live);
            same += compared.same;
            for one in compared.different {
                let place = format!("{}!{}", live.order()[one.at.sheet as usize], one.at.cell);
                if !expected.get(name.as_str()).is_some_and(|all| all.contains(&plain(&place))) {
                    others.push(format!("{name} {place}: {:?} -> {:?}", one.excel, one.here));
                }
            }
        }
    };
    let (mut same, mut others) = (0, Vec::new());
    std::thread::scope(|scope| {
        let all: Vec<_> = (0..threads).map(|_| scope.spawn(read)).collect();
        for (some, more) in all.into_iter().map(|one| one.join().unwrap()) {
            same += some;
            others.extend(more);
        }
    });
    assert!(paths.len() > 50 && same > 85_000, "{} files, {same} the same", paths.len());
    assert!(others.len() <= OTHERS, "{} others:\n{}", others.len(), others.join("\n"));
}
