//! Which rows a query made each of its rows from.
//!
//! DuckDB gives a query as a tree and takes one back. Here the tree of a step becomes that of another query, which has
//! one row for every way in which rows of its inputs came together, before any grouping: the numbers of those rows, and
//! the values that the step gave them. Where those values are the ones of a row of the step, the two belong together.
//! What cannot be followed so is left out and never guessed.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

/// The hidden column with the number of a row in input `n`.
pub(crate) fn row_of(n: usize) -> String {
    format!("__row{n}")
}

/// One of the queries that a step stacks, or its only one.
#[derive(Debug)]
pub(crate) struct Ways {
    /// Has `__e<n>` for column `n` of the step where it is known, and `__row<n>` for each of `inputs`.
    pub tree: Value,
    /// The columns of the step that can be told from this.
    pub columns: HashSet<usize>,
    /// Those that this part leaves empty, since only others have them.
    pub empty: HashSet<usize>,
    /// The numbers of the inputs, and whether `__row<n>` is a list of rows that were added up.
    pub inputs: BTreeMap<usize, bool>,
    /// What may have left a row out, as places in the text of the step.
    pub condition: Option<(usize, usize)>,
    pub latest: Option<(usize, usize)>,
    pub joins: bool,
    /// Some columns are missing in `columns`, so two rows that differ can seem to be the same.
    pub late: bool,
}

#[derive(Debug)]
pub(crate) struct Lineage {
    pub parts: Vec<Ways>,
    /// Each way gives one row of the step at most, so equal rows can be told apart by their order.
    pub one_to_one: bool,
    /// Every column was looked at and nothing was left open.
    pub sure: bool,
    /// Steps that it reads rows of and whose rows are not followed.
    pub lost: HashSet<usize>,
    /// Steps that it asks for a value. Those that only a condition asks are in neither.
    pub values: HashSet<usize>,
}

/// What a query can read.
pub(crate) struct Known<'a> {
    /// The columns of each earlier step in small letters, by its name in small letters, and its number.
    pub steps: &'a HashMap<String, (usize, HashSet<String>)>,
    /// The number that a file has as an input. Without it the rows of a file are not numbered.
    pub file: Option<usize>,
    /// Functions that make one value of many.
    pub aggregates: &'a HashSet<String>,
    /// A subquery that gives the rows of the table `x` and numbers them as `__row<file>`.
    pub numbered: Option<Value>,
    /// Columns whose sum is not the same each time.
    pub inexact: HashSet<usize>,
    /// The expressions of `FORMS`.
    pub forms: &'a [Value],
}

/// How DuckDB writes the expressions that gather rows, with `x` and `y` for what goes in.
pub(crate) const FORMS: &str = "select list(x), flatten(list(x)), list_value(x), list_concat(x, y), null::bigint, null::bigint[]";
const LIST: usize = 0;
const FLATTEN: usize = 1;
const ONE: usize = 2;
const BOTH: usize = 3;
const NO_ROW: usize = 4;
const NO_ROWS: usize = 5;

/// Functions that give the same for the same rows in any order.
const STEADY: [&str; 6] = ["count_star", "count", "sum", "min", "max", "avg"];

/// An expression for the number of a row, and whether it is a list of them.
type Pointer = (Value, bool);

/// A name in `from`, and what is known behind it.
#[derive(Clone, Debug)]
struct Named {
    name: String,
    /// `None` when its columns are not known.
    columns: Option<HashSet<String>>,
    rows: BTreeMap<usize, bool>,
}

/// A query that was named with `with`.
#[derive(Clone)]
struct With {
    rows: BTreeMap<usize, bool>,
    seen: HashSet<usize>,
}

struct Reader<'a> {
    known: &'a Known<'a>,
    named: HashMap<String, With>,
    using: HashSet<String>,
    joins: bool,
    /// The steps that were read.
    seen: HashSet<usize>,
    /// To follow the rows, a query within this one gives more of them.
    more: bool,
}

fn lower(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_lowercase()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Whether `found` holds somewhere in an expression, but not in a query within it.
fn anywhere(expression: &Value, found: &dyn Fn(&Value) -> bool) -> bool {
    if expression["class"] == "SUBQUERY" {
        return false;
    }
    found(expression)
        || match expression {
            Value::Array(all) => all.iter().any(|one| anywhere(one, found)),
            Value::Object(all) => all.values().any(|one| anywhere(one, found)),
            _ => false,
        }
}

/// Where an expression stands in the text. The place that DuckDB gives for some is only that of their operator.
fn place(expression: &Value) -> Option<(usize, usize)> {
    let number = |key: &str| usize::try_from(expression[key].as_u64()?).ok();
    let own = number("query_location").zip(number("query_location_length"));
    let own =
        own.filter(|(_, long)| *long > 0).and_then(|(at, long)| Some((at, at.checked_add(long)?)));
    let within: Vec<&Value> = match expression {
        Value::Array(all) => all.iter().collect(),
        Value::Object(all) => all.values().collect(),
        _ => vec![],
    };
    let all = within.into_iter().filter_map(place).chain(own);
    all.reduce(|one, other| (one.0.min(other.0), one.1.max(other.1)))
}

/// The names of the tables that queries within an expression read.
fn asked(expression: &Value, names: &mut HashSet<String>) {
    match expression {
        Value::Array(all) => all.iter().for_each(|one| asked(one, names)),
        Value::Object(all) => {
            if expression["type"] == "BASE_TABLE" {
                names.insert(lower(&expression["table_name"]));
            }
            all.values().for_each(|one| asked(one, names));
        }
        _ => {}
    }
}

/// One of the expressions of `FORMS`, with others in the place of `x` and `y`.
fn form(form: &Value, x: &Value, y: &Value) -> Value {
    if form["class"] == "COLUMN_REF" {
        return if form["column_names"][0] == "x" { x.clone() } else { y.clone() };
    }
    match form {
        Value::Array(all) => all.iter().map(|one| self::form(one, x, y)).collect(),
        Value::Object(all) => {
            Value::Object(all.iter().map(|(k, one)| (k.clone(), self::form(one, x, y))).collect())
        }
        other => other.clone(),
    }
}

fn column(names: &[&str], alias: &str) -> Value {
    json!({
        "class": "COLUMN_REF", "type": "COLUMN_REF", "alias": alias,
        "query_location": 0, "query_location_length": 0, "column_names": names,
    })
}

/// `tree` is what DuckDB gives for the query of a step with these `columns`.
pub(crate) fn read(tree: &Value, columns: &[String], known: &Known) -> Option<Lineage> {
    let [statement] = list(&tree["statements"]) else { return None };
    let mut parts = Vec::new();
    let mut lineage = Lineage {
        parts: vec![],
        one_to_one: true,
        sure: true,
        lost: HashSet::new(),
        values: HashSet::new(),
    };
    flatten(&statement["node"], false, &mut parts, &mut lineage.one_to_one)?;
    for (node, by_name) in parts {
        let ways = part(node, by_name, columns, known, &mut lineage)?;
        lineage.parts.push(ways);
    }
    Some(lineage)
}

/// The queries that are stacked on each other. Of `except` and `intersect` only the first gives rows.
fn flatten(
    node: &Value,
    by_name: bool,
    parts: &mut Vec<(Value, bool)>,
    one_to_one: &mut bool,
) -> Option<()> {
    match node["type"].as_str()? {
        "SELECT_NODE" => parts.push((node.clone(), by_name)),
        "SET_OPERATION_NODE" => {
            let kind = node["setop_type"].as_str()?;
            let union = kind.starts_with("UNION");
            *one_to_one &= union && node["setop_all"] == true;
            let children = list(&node["children"]);
            let children = if union { children } else { children.get(..1)? };
            for child in children {
                let mut child = child.clone();
                // What is named above all of them is named for each.
                let mut names = list(&node["cte_map"]["map"]).to_vec();
                names.extend_from_slice(list(&child["cte_map"]["map"]));
                child["cte_map"]["map"] = json!(names);
                flatten(&child, by_name || kind == "UNION_BY_NAME", parts, one_to_one)?;
            }
        }
        _ => return None,
    }
    Some(())
}

fn part(
    mut node: Value,
    by_name: bool,
    columns: &[String],
    known: &Known,
    lineage: &mut Lineage,
) -> Option<Ways> {
    let mut reader = Reader {
        known,
        named: HashMap::new(),
        using: HashSet::new(),
        joins: false,
        seen: HashSet::new(),
        more: false,
    };
    let mut sure = true;
    reader.names(&mut node);
    let from = reader.from(&mut node["from_table"]);
    let is_aggregate = |e: &Value| {
        e["class"] == "FUNCTION" && known.aggregates.contains(&lower(&e["function_name"]))
    };
    let is_window = |e: &Value| e["class"] == "WINDOW";
    let is_chance = |e: &Value| {
        let name = lower(&e["function_name"]);
        e["class"] == "FUNCTION" && (name.contains("random") || name.contains("uuid"))
    };
    let is_star = |e: &Value| e["class"] == "STAR";
    let selected = list(&node["select_list"]).to_vec();
    let mut names = HashSet::new();
    selected.iter().for_each(|e| asked(e, &mut names));
    let values = names.iter().filter_map(|name| Some(known.steps.get(name)?.0));
    lineage.values.extend(values);
    let at_once = |e: &Value| anywhere(e, &|e| is_aggregate(e) || is_window(e) || is_chance(e));
    // An expression can use the name of an earlier one, unless a column has that name.
    let mut late_names: HashSet<String> = HashSet::new();
    let is_column =
        |name: &str| from.iter().any(|one| one.columns.as_ref().is_some_and(|c| c.contains(name)));
    let uses = |e: &Value, late: &HashSet<String>| {
        anywhere(e, &|e| match list(&e["column_names"]) {
            [name] => late.contains(&lower(name)) && !is_column(&lower(name)),
            _ => false,
        })
    };
    for expression in &selected {
        if at_once(expression) || uses(expression, &late_names) {
            late_names.insert(lower(&expression["alias"]));
        }
    }
    let late = |e: &Value| at_once(e) || uses(e, &late_names);
    let grouped = !list(&node["group_expressions"]).is_empty()
        || node["aggregate_handling"] == "FORCE_AGGREGATES"
        || !node["having"].is_null()
        || selected.iter().any(|e| anywhere(e, &is_aggregate));
    let distinct = list(&node["modifiers"]).iter().any(|m| m["type"] == "DISTINCT_MODIFIER");
    lineage.one_to_one &= !grouped && !distinct;
    // Which expression gives which column.
    let mut gives: HashMap<usize, Value> = HashMap::new();
    let mut taken = HashSet::new();
    let mut late_columns = Vec::new();
    let stars: Vec<usize> =
        (0..selected.len()).filter(|n| anywhere(&selected[*n], &is_star)).collect();
    let before = stars.first().copied().unwrap_or(selected.len());
    let after = stars.last().map_or(0, |last| selected.len() - last - 1);
    let mut give = |to: Option<usize>, expression: &Value| {
        let Some(to) = to else { return };
        taken.insert(to);
        if late(expression) {
            late_columns.push((to, expression.clone()));
        } else {
            gives.insert(to, expression.clone());
        }
    };
    let named = |name: &str| columns.iter().position(|c| c.to_lowercase() == name);
    let position = |n: usize, expression: &Value| -> Option<usize> {
        if by_name {
            let alias = lower(&expression["alias"]);
            let last = || list(&expression["column_names"]).last().map(lower);
            return named(&if alias.is_empty() { last()? } else { alias });
        }
        let from_end = columns.len().checked_sub(selected.len() - n);
        if n < before { Some(n) } else { from_end }.filter(|n| *n < columns.len())
    };
    for (n, expression) in selected.iter().enumerate() {
        if n < before || n >= selected.len() - after {
            give(position(n, expression), expression);
        } else if !stars.contains(&n) {
            // Between two stars its place is not known, but its name is.
            let alias = lower(&expression["alias"]);
            let last = list(&expression["column_names"]).last().map(lower);
            let name = if alias.is_empty() { last.unwrap_or_default() } else { alias };
            give(named(&name), expression);
        }
    }
    if !stars.is_empty() {
        let within = before..columns.len().saturating_sub(after);
        let through = (0..columns.len()).filter(|n| by_name || within.contains(n));
        for n in through.filter(|n| !taken.contains(n)).collect::<Vec<_>>() {
            let stars = stars.iter().map(|s| &selected[*s]);
            if let Some(expression) = reader.starred(&columns[n].to_lowercase(), stars, &from) {
                taken.insert(n);
                if !late(&expression) {
                    gives.insert(n, expression);
                }
            }
        }
    }
    let empty: HashSet<usize> = match by_name {
        true => (0..columns.len()).filter(|n| !taken.contains(n)).collect(),
        false => HashSet::new(),
    };
    sure &= taken.len() + empty.len() == columns.len();
    // A group whose key is not shown cannot be told from another with the same values, and rows of subtotals have no
    // value where the rows they stand for have one. Then the groups stay, each with a list of its rows.
    let shown = list(&node["group_expressions"]).len() <= gives.len();
    let whole = grouped && stars.is_empty() && (!shown || list(&node["group_sets"]).len() > 1);
    sure &= shown || !grouped;
    if whole && !reader.more {
        let steady = |e: &Value| {
            !anywhere(e, &|e| {
                let name = lower(&e["function_name"]);
                is_window(e) || is_chance(e) || is_aggregate(e) && !STEADY.contains(&name.as_str())
            })
        };
        let good = |(n, e): &(usize, Value)| !known.inexact.contains(n) && steady(e);
        gives.extend(late_columns.iter().filter(|one| good(one)).cloned());
    }

    let keep = |e: &&Value| {
        !lower(&e["alias"]).is_empty() && !anywhere(e, &is_star) && (whole || !late(e))
    };
    let mut select: Vec<Value> = selected.iter().filter(keep).cloned().collect();
    for (n, expression) in &gives {
        let mut expression = expression.clone();
        expression["alias"] = json!(format!("__e{n}"));
        select.push(expression);
    }
    let mut inputs = BTreeMap::new();
    for (row, pointer) in reader.pointers(&from, whole) {
        inputs.insert(row, pointer.1);
        select.push(named_row(pointer.0, row));
    }
    lineage.one_to_one &= !inputs.values().any(|is_list| *is_list);
    lineage.lost.extend(reader.seen.iter().filter(|n| !inputs.contains_key(n)));
    let ways = Ways {
        condition: place(&node["where_clause"]),
        latest: place(&node["qualify"]).or(place(&node["having"])),
        joins: reader.joins,
        late: !late_columns.is_empty(),
        columns: gives.keys().copied().collect(),
        empty,
        inputs,
        tree: {
            node["select_list"] = json!(select);
            node["modifiers"] = json!([]);
            node["qualify"] = Value::Null;
            node["sample"] = Value::Null;
            if !whole {
                node["group_expressions"] = json!([]);
                node["group_sets"] = json!([]);
                node["aggregate_handling"] = json!("STANDARD_HANDLING");
                node["having"] = Value::Null;
            }
            json!({ "error": false, "statements": [{ "node": node, "named_param_map": [] }] })
        },
    };
    lineage.sure &= sure;
    Some(ways)
}

fn named_row(mut pointer: Value, row: usize) -> Value {
    pointer["alias"] = json!(row_of(row));
    pointer
}

impl Named {
    fn pointer(&self, row: usize) -> Value {
        let row = row_of(row);
        match self.name.as_str() {
            "" => column(&[&row], &row),
            name => column(&[name, &row], &row),
        }
    }
}

impl Reader<'_> {
    /// The queries that stand before this one under `with`.
    fn names(&mut self, node: &mut Value) {
        for one in node["cte_map"]["map"].as_array_mut().into_iter().flatten() {
            let name = lower(&one["key"]);
            let outside = std::mem::take(&mut self.seen);
            let rows = self.within(&mut one["value"]["query_node"]);
            let renames = !list(&one["value"]["aliases"]).is_empty();
            let seen = std::mem::replace(&mut self.seen, outside);
            let rows = if renames { BTreeMap::new() } else { rows };
            self.named.insert(name, With { rows, seen });
        }
    }

    /// One expression for each input in `from`. In a grouped query it is a list of all rows of a group.
    fn pointers(&self, from: &[Named], grouped: bool) -> BTreeMap<usize, Pointer> {
        let mut all: BTreeMap<usize, Pointer> = BTreeMap::new();
        let none = Value::Null;
        for one in from {
            for (row, is_list) in &one.rows {
                let mut next = (one.pointer(*row), *is_list);
                if let Some(before) = all.remove(row) {
                    // It is read twice, and both rows belong to it.
                    let [x, y] = [before, next].map(|(pointer, is_list)| match is_list {
                        true => pointer,
                        false => form(&self.known.forms[ONE], &pointer, &none),
                    });
                    next = (form(&self.known.forms[BOTH], &x, &y), true);
                }
                all.insert(*row, next);
            }
        }
        if grouped {
            for (pointer, is_list) in all.values_mut() {
                let gather = if *is_list { FLATTEN } else { LIST };
                *pointer = form(&self.known.forms[gather], pointer, &none);
                *is_list = true;
            }
        }
        all
    }

    /// Let a query within another one show the rows it reads, where it can. Gives their inputs.
    fn within(&mut self, node: &mut Value) -> BTreeMap<usize, bool> {
        let mut found = Vec::new();
        if self.gather(node, &mut found).is_none() {
            return BTreeMap::new();
        }
        let mut rows: BTreeMap<usize, bool> = BTreeMap::new();
        for (row, (_, is_list)) in found.iter().flatten() {
            *rows.entry(*row).or_default() |= is_list;
        }
        self.show(node, &mut found.into_iter(), &rows);
        rows
    }

    /// The rows that each of the stacked queries in `node` reads, in their order.
    fn gather(
        &mut self,
        node: &mut Value,
        found: &mut Vec<BTreeMap<usize, Pointer>>,
    ) -> Option<()> {
        let outside = self.named.clone();
        self.names(node);
        let done = self.gather_named(node, found);
        self.named = outside;
        done
    }

    fn gather_named(
        &mut self,
        node: &mut Value,
        found: &mut Vec<BTreeMap<usize, Pointer>>,
    ) -> Option<()> {
        if node["type"] == "SET_OPERATION_NODE" {
            self.more |= node["setop_all"] != true;
            let union = node["setop_type"].as_str().is_some_and(|kind| kind.starts_with("UNION"));
            let mut done = Some(());
            for child in node["children"].as_array_mut()? {
                // All are read, so that all are seen.
                done = done.and(self.gather(child, found));
            }
            return done.filter(|()| union);
        }
        if node["type"] != "SELECT_NODE" {
            return None;
        }
        let from = self.from(&mut node["from_table"]);
        let selected = list(&node["select_list"]);
        let is_aggregate = |e: &Value| {
            e["class"] == "FUNCTION" && self.known.aggregates.contains(&lower(&e["function_name"]))
        };
        let grouped = !list(&node["group_expressions"]).is_empty()
            || node["aggregate_handling"] == "FORCE_AGGREGATES"
            || selected.iter().any(|e| anywhere(e, &is_aggregate));
        let strange = |e: &Value| e["columns"] == true || !e["expr"].is_null();
        if selected.iter().any(|e| anywhere(e, &|e| e["class"] == "STAR" && strange(e))) {
            return None;
        }
        self.more |= list(&node["modifiers"]).iter().any(|m| m["type"] == "DISTINCT_MODIFIER");
        for star in node["select_list"].as_array_mut()?.iter_mut().filter(|e| e["class"] == "STAR")
        {
            // It shows the hidden columns too, but not in the same place for each query.
            let of = lower(&star["relation_name"]);
            let shown = from.iter().filter(|one| of.is_empty() || one.name.to_lowercase() == of);
            let shown: HashSet<usize> = shown.flat_map(|one| one.rows.keys().copied()).collect();
            star["exclude_list"]
                .as_array_mut()?
                .extend(shown.into_iter().map(|n| json!(row_of(n))));
        }
        found.push(self.pointers(&from, grouped));
        Some(())
    }

    /// Give each of the stacked queries a column for every one of `rows`.
    fn show(
        &self,
        node: &mut Value,
        found: &mut impl Iterator<Item = BTreeMap<usize, Pointer>>,
        rows: &BTreeMap<usize, bool>,
    ) {
        if let Some(children) = node["children"].as_array_mut() {
            return children.iter_mut().for_each(|child| self.show(child, found, rows));
        }
        let mut pointers = found.next().unwrap_or_default();
        let forms = &self.known.forms;
        for (row, is_list) in rows {
            let pointer = match (pointers.remove(row), *is_list) {
                (Some((pointer, false)), true) => form(&forms[ONE], &pointer, &Value::Null),
                (Some((pointer, _)), _) => pointer,
                (None, true) => forms[NO_ROWS].clone(),
                (None, false) => forms[NO_ROW].clone(),
            };
            if let Some(all) = node["select_list"].as_array_mut() {
                all.push(named_row(pointer, *row));
            }
        }
    }

    /// What can be named in a query that reads from `from`.
    fn from(&mut self, from: &mut Value) -> Vec<Named> {
        let alias = from["alias"].as_str().unwrap_or_default().to_string();
        match from["type"].as_str().unwrap_or_default() {
            "EMPTY" => vec![],
            "BASE_TABLE" => {
                let table = from["table_name"].as_str().unwrap_or_default().to_string();
                let key = table.to_lowercase();
                let name = if alias.is_empty() { table } else { alias };
                if let Some(with) = self.named.get(&key) {
                    self.seen.extend(&with.seen);
                    return vec![Named { name, columns: None, rows: with.rows.clone() }];
                }
                let Some((n, columns)) = self.known.steps.get(&key) else {
                    // A name that is no step is that of a file.
                    return vec![self.numbered(from, name)];
                };
                self.seen.insert(*n);
                let renames = !list(&from["column_name_alias"]).is_empty();
                let columns = (!renames).then(|| columns.clone());
                vec![Named { name, columns, rows: [(*n, false)].into() }]
            }
            "JOIN" => {
                self.joins = true;
                self.using.extend(list(&from["using_columns"]).iter().map(lower));
                let mut all = self.from(&mut from["left"]);
                // Of these the right side only says whether a row stays.
                if !matches!(from["join_type"].as_str(), Some("SEMI" | "ANTI")) {
                    all.extend(self.from(&mut from["right"]));
                }
                all
            }
            "SUBQUERY" => {
                let mut rows = self.within(&mut from["subquery"]["node"]);
                if !list(&from["column_name_alias"]).is_empty() {
                    rows.clear();
                }
                vec![Named { name: alias, columns: None, rows }]
            }
            "PIVOT" => {
                let source = self.from(&mut from["source"]);
                // Columns to rows keeps every other column, also the hidden one. Rows to columns adds up.
                let turns = !list(&from["aggregates"]).is_empty();
                let rows = source.into_iter().filter(|_| !turns).flat_map(|one| one.rows).collect();
                vec![Named { name: alias, columns: None, rows }]
            }
            "TABLE_FUNCTION" => {
                let function = lower(&from["function"]["function_name"]);
                let name = if alias.is_empty() { function.clone() } else { alias };
                match function.starts_with("read_") {
                    true => vec![self.numbered(from, name)],
                    false => vec![Named { name, columns: None, rows: BTreeMap::new() }],
                }
            }
            _ => vec![Named { name: alias, columns: None, rows: BTreeMap::new() }],
        }
    }

    /// Number the rows of the file that `from` reads.
    fn numbered(&self, from: &mut Value, name: String) -> Named {
        let mut rows = BTreeMap::new();
        if let Some((mut around, n)) = self.known.numbered.clone().zip(self.known.file) {
            around["alias"] = json!(name);
            around["subquery"]["node"]["from_table"] = from.take();
            *from = around;
            rows.insert(n, false);
        }
        Named { name, columns: None, rows }
    }

    /// What a star gives for the column `name` of the step.
    fn starred<'v>(
        &self,
        name: &str,
        stars: impl Iterator<Item = &'v Value>,
        from: &[Named],
    ) -> Option<Value> {
        for star in stars {
            if star["class"] != "STAR" || star["columns"] == true || !star["expr"].is_null() {
                continue;
            }
            if let Some(one) = list(&star["replace_list"]).iter().find(|r| lower(&r["key"]) == name)
            {
                return Some(one["value"].clone());
            }
            let renamed = list(&star["rename_list"]).iter().find(|r| lower(&r["value"]) == name);
            let real = renamed.map_or(name.to_string(), |r| lower(&r["key"]["column"]));
            let of = lower(&star["relation_name"]);
            let could: Vec<&Named> =
                from.iter().filter(|f| of.is_empty() || f.name.to_lowercase() == of).collect();
            let has =
                |one: &Named, name: &str| one.columns.as_ref().is_some_and(|c| c.contains(name));
            let have: Vec<&&Named> = could.iter().filter(|one| has(one, &real)).collect();
            if have.len() > 1 && self.using.contains(&real) {
                return Some(column(&[&real], ""));
            }
            if let Some(one) = have.first() {
                return Some(match one.name.as_str() {
                    "" => column(&[&real], ""),
                    table => column(&[table, &real], ""),
                });
            }
            // The second `id` of a join is called `id_1`.
            if let Some((start, "1")) = real.rsplit_once('_')
                && let Some(one) = could.iter().filter(|one| has(one, start)).nth(1)
            {
                return Some(column(&[&one.name, start], ""));
            }
            if could.iter().any(|one| one.columns.is_none()) {
                return Some(match of.as_str() {
                    "" => column(&[&real], ""),
                    table => column(&[table, &real], ""),
                });
            }
        }
        None
    }
}
