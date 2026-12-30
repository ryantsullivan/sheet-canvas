//! Reading a formula: whether it can be run, what its names stand for, which cells it names, and the
//! index that answers "what reads this cell".

use std::collections::{HashMap, HashSet};

use ironcalc_base::expressions::parser::Node;
use ironcalc_base::expressions::token::Error;

use crate::functions::excel_has;
use crate::types::{Cell, ErrorKind, LAST_COLUMN, LAST_ROW, QuickMap, QuickSet, Range, Reference};

/// A defined name.
#[derive(Clone)]
pub(crate) struct NameDef {
    /// The name, as defined.
    pub name: String,
    /// What it stands for, parsed as if in A1: relative references are offsets, so in another cell they
    /// mean other cells, as in Excel.
    pub written: Node,
    /// The same with the names in it replaced, or why it cannot be used.
    pub run: Result<Node, Problem>,
    /// How many nodes `run` has.
    pub size: usize,
}

/// Defined names by sheet (`None` for the whole workbook) and lower-case name.
pub(crate) type Names = HashMap<(Option<u32>, String), NameDef>;

pub(crate) fn name_key(sheet: Option<u32>, name: &str) -> (Option<u32>, String) {
    (sheet, name.to_lowercase())
}

/// The nodes directly inside a node.
pub(crate) fn children(node: &Node) -> Vec<&Node> {
    match node {
        Node::OpRangeKind { left, right }
        | Node::OpConcatenateKind { left, right }
        | Node::OpSumKind { left, right, .. }
        | Node::OpProductKind { left, right, .. }
        | Node::OpPowerKind { left, right }
        | Node::CompareKind { left, right, .. } => vec![left, right],
        Node::UnaryKind { right, .. } => vec![right],
        Node::ImplicitIntersection { child, .. } | Node::SpillRangeOperator { child } => {
            vec![child]
        }
        Node::FunctionKind { args, .. } | Node::NamedFunctionKind { args, .. } => {
            args.iter().collect()
        }
        Node::LambdaDefKind { body, .. } => vec![body],
        Node::LambdaCallKind { lambda, args } => {
            std::iter::once(lambda.as_ref()).chain(args).collect()
        }
        Node::BooleanKind(_)
        | Node::NumberKind(_)
        | Node::StringKind(_)
        | Node::ReferenceKind { .. }
        | Node::RangeKind { .. }
        | Node::WrongReferenceKind { .. }
        | Node::WrongRangeKind { .. }
        | Node::ArrayKind(_)
        | Node::DefinedNameKind(_)
        | Node::TableNameKind(_)
        | Node::NamedVariableKind { .. }
        | Node::ErrorKind(_)
        | Node::ParseErrorKind { .. }
        | Node::EmptyArgKind => Vec::new(),
    }
}

/// The nodes directly inside a node, to be changed.
pub(crate) fn children_mut(node: &mut Node) -> Vec<&mut Node> {
    match node {
        Node::OpRangeKind { left, right }
        | Node::OpConcatenateKind { left, right }
        | Node::OpSumKind { left, right, .. }
        | Node::OpProductKind { left, right, .. }
        | Node::OpPowerKind { left, right }
        | Node::CompareKind { left, right, .. } => vec![left, right],
        Node::UnaryKind { right, .. } => vec![right],
        Node::ImplicitIntersection { child, .. } | Node::SpillRangeOperator { child } => {
            vec![child]
        }
        Node::FunctionKind { args, .. } | Node::NamedFunctionKind { args, .. } => {
            args.iter_mut().collect()
        }
        Node::LambdaDefKind { body, .. } => vec![body],
        Node::LambdaCallKind { lambda, args } => {
            std::iter::once(lambda.as_mut()).chain(args).collect()
        }
        _ => Vec::new(),
    }
}

/// The range a reference node stands for when its formula is in `at`; `None` for any other node, and
/// for a reference that falls off the sheet.
pub(crate) fn range_of(node: &Node, at: Cell) -> Option<Range> {
    let place = |absolute: bool, value: i32, base: u32, last: u32| {
        let value = if absolute { i64::from(value) } else { i64::from(value) + i64::from(base) };
        u32::try_from(value).ok().filter(|v| (1..=last).contains(v))
    };
    let row = |absolute, value| place(absolute, value, at.row, LAST_ROW);
    let col = |absolute, value| place(absolute, value, at.col, LAST_COLUMN);
    match node {
        Node::ReferenceKind {
            sheet_index,
            absolute_row,
            absolute_column,
            row: r,
            column: c,
            ..
        } => {
            let cell = Cell::new(*sheet_index, row(*absolute_row, *r)?, col(*absolute_column, *c)?);
            Some(cell.into())
        }
        Node::RangeKind {
            sheet_index,
            absolute_row1,
            absolute_column1,
            row1,
            column1,
            absolute_row2,
            absolute_column2,
            row2,
            column2,
            ..
        } => Some(Range::new(
            *sheet_index,
            (row(*absolute_row1, *row1)?, col(*absolute_column1, *column1)?),
            (row(*absolute_row2, *row2)?, col(*absolute_column2, *column2)?),
        )),
        _ => None,
    }
}

/// Why a formula is not run.
#[derive(Clone, Debug)]
pub(crate) struct Problem {
    pub error: ErrorKind,
    pub uses: Vec<String>,
    pub why: String,
}

impl Problem {
    pub fn unreadable(why: impl Into<String>) -> Self {
        Self { error: ErrorKind::Unreadable, uses: Vec::new(), why: why.into() }
    }

    pub fn unsupported(why: impl Into<String>) -> Self {
        Self { error: ErrorKind::Unsupported, uses: Vec::new(), why: why.into() }
    }
}

/// Excel's own limits on a formula.
const LONGEST: usize = 8192;
const DEEPEST_BRACKETS: usize = 64;
/// How deep a parsed formula may go. A chain such as `A1+A2+…` is one level for each term, and IronCalc
/// uses the stack for each, with no way to recover when it runs out.
const DEEPEST_NODE: usize = 256;
/// How large a formula may grow once the names in it are replaced by what they stand for.
const LARGEST: usize = 20_000;

/// Refuse a formula that could exhaust the stack while it is read, before reading it. `body` has no
/// leading `=`.
pub(crate) fn readable(body: &str) -> Result<(), Problem> {
    if body.is_empty() {
        return Err(Problem::unreadable("The formula is empty."));
    }
    if body.chars().count() > LONGEST {
        return Err(Problem::unreadable("The formula is longer than 8,192 characters."));
    }
    let (mut depth, mut signs, mut quote) = (0usize, 0usize, None);
    let mut column = 0usize;
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if let Some(open) = quote {
            // A doubled quote closes and opens again, which comes to the same.
            quote = (c != open).then_some(open);
            continue;
        }
        // Column names in a table reference hold any character, with ' before a special one.
        if column > 0 || c == '[' {
            match c {
                '[' => column += 1,
                ']' => column -= 1,
                '\'' => _ = chars.next(),
                _ => {}
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' | '{' => depth += 1,
            ')' | '}' if depth == 0 => {
                return Err(Problem::unreadable("The formula closes a bracket it did not open."));
            }
            ')' | '}' => depth -= 1,
            _ => {}
        }
        match c {
            '+' | '-' | '@' => signs += 1,
            c if c.is_whitespace() => {}
            _ => signs = 0,
        }
        if depth > DEEPEST_BRACKETS || signs > DEEPEST_BRACKETS {
            return Err(Problem::unreadable("The formula nests more than 64 levels deep."));
        }
    }
    Ok(())
}

fn too_large() -> Problem {
    Problem::unsupported("The formula has too many steps in a row. Split it over several cells.")
}

/// How many nodes a parsed formula has, or an error when it is too deep to run safely. Walks without
/// recursion, for that very reason.
pub(crate) fn runnable(node: &Node) -> Result<usize, Problem> {
    let mut left = vec![(node, 1)];
    let mut count = 0;
    while let Some((node, depth)) = left.pop() {
        count += 1;
        if depth > DEEPEST_NODE || count > LARGEST {
            return Err(too_large());
        }
        left.extend(children(node).into_iter().map(|child| (child, depth + 1)));
    }
    Ok(count)
}

/// The function a node calls, as IronCalc prints its kind: the type itself cannot be named from outside.
pub(crate) fn called(node: &Node) -> Option<String> {
    match node {
        Node::FunctionKind { kind, .. } => Some(format!("{kind:?}")),
        _ => None,
    }
}

/// The parameters of a LAMBDA, in lower case.
pub(crate) fn parameter_names(node: &Node) -> Vec<String> {
    let Node::LambdaDefKind { parameters, .. } = node else { return Vec::new() };
    let name = |parameter| {
        // It is private to IronCalc, and shows when printed: NamedVariable { name: "x", … }.
        format!("{parameter:?}").split('"').nth(1).unwrap_or_default().to_lowercase()
    };
    parameters.iter().map(name).collect()
}

/// A variable of a `LET` may be called what a defined name is, and hides it. IronCalc reads the name
/// there: put the variable back. For a formula that is [`runnable`].
pub(crate) fn hide_names(node: &mut Node) {
    fn go(node: &mut Node, bound: &mut Vec<String>) {
        if let Node::DefinedNameKind((name, ..)) = node {
            if bound.contains(&name.to_lowercase()) {
                *node = Node::NamedVariableKind { name: name.clone(), id: None };
            }
            return;
        }
        let outside = bound.len();
        let pairs = called(node).is_some_and(|name| name == "Let");
        let mut inside = children_mut(node);
        let last = inside.len().saturating_sub(1);
        for at in 0..inside.len() {
            if pairs && at % 2 == 0 && at < last {
                let variable = &mut *inside[at];
                if let Node::DefinedNameKind((name, ..)) = variable {
                    *variable = Node::NamedVariableKind { name: name.clone(), id: None };
                }
                continue;
            }
            go(inside[at], bound);
            if let Some(Node::NamedVariableKind { name, .. }) =
                at.checked_sub(1).filter(|_| pairs).map(|at| &*inside[at])
            {
                bound.push(name.to_lowercase());
            }
        }
        bound.truncate(outside);
    }
    go(node, &mut Vec::new());
}

/// Where a formula to be resolved stands.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Place {
    Cell,
    /// In a name. Whatever it leaves unbound is an error here, not the variable of a `LET` that happens
    /// to use the name.
    Name,
}

/// Turn a formula as written into the one to run: every name replaced by what it stands for. IronCalc
/// has names of its own, but takes only references, and looks each one up by reading through them all.
/// `Ok(None)` when the formula runs as it is, and an error when something in it cannot be computed.
pub(crate) fn resolve(
    node: &Node,
    sheet: u32,
    names: &Names,
    place: Place,
) -> Result<Option<Node>, Problem> {
    let mut walk = Resolve {
        names,
        sheet,
        place,
        bound: Vec::new(),
        lacks: Vec::new(),
        size: 0,
        changed: false,
    };
    let mut named = false;
    let mut left = vec![node];
    while let Some(node) = left.pop() {
        match node {
            Node::ParseErrorKind { message, .. } => {
                return Err(Problem::unreadable(format!("The formula cannot be read: {message}")));
            }
            // A table named without brackets, as in ROWS(Sales).
            Node::TableNameKind(name) => walk.lacks.push(name.clone()),
            Node::DefinedNameKind(_) | Node::NamedFunctionKind { .. } => named = true,
            Node::NamedVariableKind { .. } => named |= place == Place::Name,
            // It would print the formula that runs, which is not always the one that was written.
            _ if called(node).is_some_and(|name| name == "Formulatext") => {
                walk.lacks.push("FORMULATEXT".into());
            }
            _ => {}
        }
        left.extend(children(node));
    }
    let mut run = None;
    if named {
        let mut copy = node.clone();
        walk.go(&mut copy)?;
        run = walk.changed.then_some(copy);
    }
    let mut lacks = walk.lacks;
    if lacks.is_empty() {
        return Ok(run);
    }
    lacks.sort_unstable();
    lacks.dedup();
    let why = format!("{} is not supported.", lacks.join(", "));
    Err(Problem { error: ErrorKind::Unsupported, uses: lacks, why })
}

struct Resolve<'a> {
    names: &'a Names,
    sheet: u32,
    place: Place,
    /// The variables of the `LET`s and `LAMBDA`s around the node, in lower case.
    bound: Vec<String>,
    lacks: Vec<String>,
    /// How many nodes the names have brought in.
    size: usize,
    changed: bool,
}

impl Resolve<'_> {
    fn go(&mut self, node: &mut Node) -> Result<(), Problem> {
        let outside = self.bound.len();
        if called(node).is_some_and(|name| name == "Let") {
            let Node::FunctionKind { args, .. } = node else { return Ok(()) };
            let last = args.len().saturating_sub(1);
            for at in 0..args.len() {
                // Name, value, name, value and so on, then the result. A value sees the names before it.
                if at % 2 == 1 || at == last {
                    self.go(&mut args[at])?;
                    if let Node::NamedVariableKind { name, .. } = &args[at - at.min(1)] {
                        self.bound.push(name.to_lowercase());
                    }
                }
            }
            self.bound.truncate(outside);
            return Ok(());
        }
        self.bound.extend(parameter_names(node));
        for child in children_mut(node) {
            self.go(child)?;
        }
        self.bound.truncate(outside);

        let bound = |name: &str| self.bound.contains(&name.to_lowercase());
        let unknown = match node {
            Node::DefinedNameKind((name, scope, _)) => {
                if let Some(def) = self.names.get(&name_key(*scope, name)) {
                    *node = self.stands_for(def)?;
                }
                false
            }
            Node::NamedFunctionKind { name, args, .. } if !bound(name) => {
                let known = lambda(name, self.sheet, self.names);
                if let Some(def) = known {
                    let args = std::mem::take(args);
                    let lambda = Box::new(self.stands_for(def)?);
                    *node = Node::LambdaCallKind { lambda, args };
                } else if excel_has(name) {
                    self.lacks.push(name.to_uppercase());
                }
                known.is_none()
            }
            Node::NamedVariableKind { name, .. } => !bound(name),
            _ => false,
        };
        if unknown && self.place == Place::Name {
            *node = Node::ErrorKind(Error::NAME);
            self.changed = true;
        }
        Ok(())
    }

    fn stands_for(&mut self, def: &NameDef) -> Result<Node, Problem> {
        self.changed = true;
        match &def.run {
            Ok(run) => {
                self.size += def.size;
                if self.size > LARGEST { Err(too_large()) } else { Ok(run.clone()) }
            }
            Err(Problem { error, uses, why }) => {
                let uses = if uses.is_empty() { vec![def.name.clone()] } else { uses.clone() };
                Err(Problem { error: *error, uses, why: format!("The name {}: {why}", def.name) })
            }
        }
    }
}

/// The names a formula on a sheet uses directly.
pub(crate) fn names_used(node: &Node, sheet: u32, names: &Names) -> HashSet<(Option<u32>, String)> {
    let mut found = HashSet::new();
    let mut left = vec![node];
    while let Some(node) = left.pop() {
        match node {
            Node::DefinedNameKind((name, scope, _)) => {
                found.insert(name_key(*scope, name));
            }
            Node::NamedFunctionKind { id: None, name, .. } => {
                let local = name_key(Some(sheet), name);
                found.insert(if names.contains_key(&local) { local } else { name_key(None, name) });
            }
            _ => {}
        }
        left.extend(children(node));
    }
    found
}

/// The name a call such as `Twice(4)` means on a sheet.
fn lambda<'a>(name: &str, sheet: u32, names: &'a Names) -> Option<&'a NameDef> {
    names.get(&name_key(Some(sheet), name)).or_else(|| names.get(&name_key(None, name)))
}

/// Functions that give an error when a cell they read holds one. Any other may hide it.
pub(crate) const PASS_ERRORS_ON: [&str; 13] = [
    "Abs",
    "Average",
    "If",
    "Index",
    "Indirect",
    "Max",
    "Min",
    "Offset",
    "Product",
    "Round",
    "Sqrt",
    "Sum",
    "Sumproduct",
];

/// What a formula reads.
#[derive(Default)]
pub(crate) struct Reads {
    /// The ranges it names, in order and each once.
    pub references: Vec<Reference>,
    /// Whether it also picks cells as it runs.
    pub dynamic: bool,
    /// Whether an error in a cell it picks as it runs could go unseen.
    pub hides: bool,
    /// Whether its value can be another one though no cell changed: it is random, or tells the time.
    pub restless: bool,
    /// Whether it asks for more of a cell than its value, such as whether that is a formula.
    pub peeks: bool,
    /// Whether it names an array by its first cell, as `A1#` does, which has to be a formula.
    pub spills: bool,
}

const RESTLESS: [&str; 5] = ["Rand", "Randbetween", "Randarray", "Now", "Today"];
const PEEKS: [&str; 4] = ["Cell", "Formulatext", "Info", "Isformula"];

/// What a formula in `at` reads. Walks without recursion: names can be defined by names without end.
pub(crate) fn reads(node: &Node, at: Cell, names: &Names) -> Reads {
    // The range a node is, or that a name stands for, with that name.
    fn range<'a>(node: &Node, at: Cell, names: &'a Names) -> Option<(Range, Option<&'a str>)> {
        let Node::DefinedNameKind((name, scope, _)) = node else {
            return Some((range_of(node, at)?, None));
        };
        let def = names.get(&name_key(*scope, name))?;
        Some((range_of(def.run.as_ref().ok()?, at)?, Some(&def.name)))
    }
    let mut reads = Reads::default();
    let mut seen = HashSet::new();
    let mut through = HashSet::new();
    let mut note = |reads: &mut Reads, range: Range, name: Option<&str>| {
        if seen.insert(range) {
            reads.references.push(Reference { range, name: name.map(str::to_string) });
        }
    };
    // Each node, the name the formula used to reach it, and whether a function around it hides errors.
    let mut left: Vec<(&Node, Option<&str>, bool)> = vec![(node, None, false)];
    while let Some((node, name, mut hidden)) = left.pop() {
        if let Some(range) = range_of(node, at) {
            note(&mut reads, range, name);
            continue;
        }
        let mut inside = children(node);
        let mut dynamic = false;
        if let Node::SpillRangeOperator { child } = node {
            reads.spills = true;
            reads.peeks |= range_of(child, at).is_none();
        }
        let def = match node {
            Node::FunctionKind { args, .. } => {
                let kind = called(node).unwrap_or_default();
                dynamic = kind == "Indirect" || kind == "Offset";
                reads.restless |= RESTLESS.contains(&&kind[..]);
                reads.peeks |= PEEKS.contains(&&kind[..]);
                hidden |= !PASS_ERRORS_ON.contains(&&kind[..]);
                // The third range counts from its first cell, and is of the size of the first.
                if let ("Sumif" | "Averageif", [tested, _, added]) = (&kind[..], &args[..]) {
                    if let (Some(tested), Some(added)) =
                        (range(tested, at, names), range(added, at, names))
                    {
                        let rows = tested.0.bottom - tested.0.top;
                        let cols = tested.0.right - tested.0.left;
                        for (r, used) in [tested, added] {
                            let bottom = (r.top + rows).min(LAST_ROW);
                            let right = (r.left + cols).min(LAST_COLUMN);
                            note(&mut reads, Range { bottom, right, ..r }, name.or(used));
                        }
                        inside = vec![inside[1]];
                    } else {
                        dynamic = true;
                    }
                }
                None
            }
            Node::OpRangeKind { left: first, right: last } => {
                match (range(first, at, names), range(last, at, names)) {
                    (Some((a, used)), Some((b, _))) if a.sheet == b.sheet => {
                        let all = Range {
                            sheet: a.sheet,
                            top: a.top.min(b.top),
                            left: a.left.min(b.left),
                            bottom: a.bottom.max(b.bottom),
                            right: a.right.max(b.right),
                        };
                        note(&mut reads, all, name.or(used));
                        continue;
                    }
                    _ => dynamic = true,
                }
                None
            }
            Node::LambdaDefKind { .. } | Node::LambdaCallKind { .. } => {
                hidden = true;
                None
            }
            Node::DefinedNameKind((used, scope, _)) => names.get(&name_key(*scope, used)),
            Node::NamedFunctionKind { name: used, .. } => {
                hidden = true;
                lambda(used, at.sheet, names)
            }
            _ => None,
        };
        reads.dynamic |= dynamic;
        reads.hides |= dynamic && hidden;
        left.extend(inside.into_iter().rev().map(|child| (child, name, hidden)));
        if let Some(def) = def.filter(|def| through.insert((std::ptr::from_ref(*def), hidden))) {
            left.push((&def.written, name.or(Some(&def.name)), hidden));
        }
    }
    reads
}

/// Ranges at most this many columns wide are filed under each of their columns.
const NARROW: u32 = 64;

/// The formulas that name one cell. Mostly there is one, which then takes no room of its own.
#[derive(Clone)]
enum Readers {
    One(Cell),
    More(Vec<Cell>),
}

impl Readers {
    fn all(&self) -> &[Cell] {
        match self {
            Self::One(cell) => std::slice::from_ref(cell),
            Self::More(cells) => cells,
        }
    }

    fn add(&mut self, reader: Cell) {
        match self {
            Self::One(first) => *self = Self::More(vec![*first, reader]),
            Self::More(cells) => cells.push(reader),
        }
    }
}

/// Which formulas read which cells.
#[derive(Clone, Default)]
pub(crate) struct Index {
    /// Formulas that name a single cell, by that cell.
    cells: QuickMap<Cell, Readers>,
    /// The distinct larger ranges, and the formulas that name each.
    ranges: Vec<(Range, Vec<Cell>)>,
    /// The position of each in `ranges`.
    known: QuickMap<Range, usize>,
    /// Positions in `ranges` by sheet and column, for narrow ranges.
    columns: QuickMap<(u32, u32), Vec<usize>>,
    /// Positions in `ranges` by sheet, for wide ones.
    wide: HashMap<u32, Vec<usize>>,
    /// Formulas that also pick cells as they run, and those of them that could hide an error there.
    pub dynamic: QuickSet<Cell>,
    pub hides: QuickSet<Cell>,
    /// Formulas with another value each time, and those that ask for more than values.
    pub restless: QuickSet<Cell>,
    pub peeks: QuickSet<Cell>,
    /// Formulas that name an array by its first cell.
    pub spills: QuickSet<Cell>,
}

impl Index {
    pub fn build(formulas: impl Iterator<Item = (Cell, Reads)>) -> Self {
        let mut index = Self::default();
        for (reader, reads) in formulas {
            index.add(reader, &reads);
        }
        index
    }

    /// Takes in a formula that was not there.
    pub fn add(&mut self, reader: Cell, reads: &Reads) {
        for (is, set) in self.sets(reads) {
            if is {
                set.insert(reader);
            }
        }
        for Reference { range, .. } in &reads.references {
            if range.is_cell() {
                let cell = Cell::new(range.sheet, range.top, range.left);
                let more = |readers: &mut Readers| readers.add(reader);
                self.cells.entry(cell).and_modify(more).or_insert(Readers::One(reader));
                continue;
            }
            let at = *self.known.entry(*range).or_insert_with(|| {
                let at = self.ranges.len();
                self.ranges.push((*range, Vec::new()));
                if range.right - range.left < NARROW {
                    for col in range.left..=range.right {
                        self.columns.entry((range.sheet, col)).or_default().push(at);
                    }
                } else {
                    self.wide.entry(range.sheet).or_default().push(at);
                }
                at
            });
            self.ranges[at].1.push(reader);
        }
    }

    /// Leaves out a formula, given what it read. A range that nothing reads any more stays, for the next
    /// formula with it.
    pub fn remove(&mut self, reader: Cell, reads: &Reads) {
        for (is, set) in self.sets(reads) {
            if is {
                set.remove(&reader);
            }
        }
        for Reference { range, .. } in &reads.references {
            if !range.is_cell() {
                if let Some(at) = self.known.get(range) {
                    self.ranges[*at].1.retain(|cell| *cell != reader);
                }
                continue;
            }
            let cell = Cell::new(range.sheet, range.top, range.left);
            let Some(readers) = self.cells.get_mut(&cell) else { continue };
            if let Readers::More(all) = readers {
                all.retain(|cell| *cell != reader);
            }
            if readers.all().iter().all(|cell| *cell == reader) {
                self.cells.remove(&cell);
            }
        }
    }

    fn sets(&mut self, reads: &Reads) -> [(bool, &mut QuickSet<Cell>); 5] {
        [
            (reads.dynamic, &mut self.dynamic),
            (reads.hides, &mut self.hides),
            (reads.restless, &mut self.restless),
            (reads.peeks, &mut self.peeks),
            (reads.spills, &mut self.spills),
        ]
    }

    /// How many ranges are looked at for the readers of a cell in this column.
    pub fn effort(&self, sheet: u32, col: u32) -> usize {
        let count = |ranges: Option<&Vec<usize>>| ranges.map_or(0, Vec::len);
        1 + count(self.columns.get(&(sheet, col))) + count(self.wide.get(&sheet))
    }

    /// Every formula that names a cell of `area`, in order, each once.
    pub fn readers(&self, area: Range) -> Vec<Cell> {
        let mut found: Vec<Cell> = Vec::new();
        let size = u64::from(area.bottom - area.top + 1) * u64::from(area.right - area.left + 1);
        if size > self.cells.len() as u64 {
            let inside = |cell: &Cell| {
                cell.sheet == area.sheet
                    && (area.top..=area.bottom).contains(&cell.row)
                    && (area.left..=area.right).contains(&cell.col)
            };
            let here = self.cells.iter().filter(|(cell, _)| inside(cell));
            found.extend(here.flat_map(|(_, readers)| readers.all()));
        } else {
            for row in area.top..=area.bottom {
                for col in area.left..=area.right {
                    if let Some(readers) = self.cells.get(&Cell::new(area.sheet, row, col)) {
                        found.extend(readers.all());
                    }
                }
            }
        }
        let narrow =
            (area.left..=area.right).filter_map(|col| self.columns.get(&(area.sheet, col)));
        for &at in narrow.chain(self.wide.get(&area.sheet)).flatten() {
            let (range, readers) = &self.ranges[at];
            let meets = range.top <= area.bottom
                && area.top <= range.bottom
                && range.left <= area.right
                && area.left <= range.right;
            if meets {
                found.extend(readers);
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }
}
