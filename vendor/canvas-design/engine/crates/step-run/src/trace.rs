//! Following one row: which rows it came from, back to the files, and what became of it in later steps.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use step_plan::Plan;

use crate::blame::StepError;
use crate::duck::{Said, Session};
use crate::lineage::{self, FORMS, Known, Lineage, Ways, row_of};
use crate::query::{name, text};
use crate::results::{Kind, kind};
use crate::run::{Job, Runner, State, Stop, attach, check, part, plain, same, set_all};
use crate::side::Question;
use crate::store::{Made, Sure};

/// Where a row came from and what became of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Trace {
    /// `ready`, `running`, or `failed` when a later step does not run. The others are followed all the same.
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<StepError>,
    /// When the rows of the step itself were made, to tell whether they are still those that are shown.
    pub at: Option<u64>,
    /// In run order. A step that the row has nothing to do with is not here.
    pub steps: Vec<Followed>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Where {
    Before,
    Here,
    After,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Followed {
    pub step: String,
    pub place: Where,
    /// How many of its rows belong to the one that is followed.
    pub count: u64,
    pub columns: Vec<String>,
    /// The first of them.
    pub rows: Vec<TraceRow>,
    /// Whether exactly these belong to it. If not, they have the same values in the columns that have the same names, and
    /// there can be too many.
    pub sure: bool,
    /// The files that these rows were read from.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<TraceFile>,
    /// The row ends here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_out: Option<LeftOut>,
    /// Why the row could not be followed to this step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untraced: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TraceRow {
    /// Counted from 0, as in `ask`.
    pub row: u64,
    pub values: Vec<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TraceFile {
    pub file: String,
    /// The first rows, counted from 1 below the names of the columns. Empty when they are not known.
    pub rows: Vec<u64>,
    /// How many there are, if they are known.
    pub count: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Why {
    /// It does not meet the `condition`.
    Filter,
    /// It has no partner in a join, or one where it must have none.
    Join,
    /// A limit, or something else.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LeftOut {
    pub why: Why,
    /// The condition as it is in the query.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
}

/// How many rows are shown for a step.
const ROWS: usize = 10;
/// A larger file is not read again to number its rows.
const FILE: u64 = 200 << 20;

/// A query that gives the ways rows came together, with columns `c<n>` and `r<input>`.
struct Link {
    sql: String,
    /// The same without its conditions.
    open: String,
    columns: Vec<usize>,
    inputs: Vec<usize>,
    one_to_one: bool,
    sure: bool,
    parts: Vec<Ways>,
    /// Steps that have to be followed by the names of their columns.
    lost: HashSet<usize>,
    /// Steps that it asks for a value.
    values: HashSet<usize>,
}

struct Tracer<'a> {
    session: Session,
    plan: &'a Plan,
    made: Vec<Option<Made>>,
    aggregates: HashSet<String>,
    /// The tree of a subquery that numbers the rows of what it reads.
    numbered: Value,
    /// The trees of `FORMS`.
    forms: Vec<Value>,
    /// Steps that have rows of the trace, in the table `s<n>`, and whether exactly those.
    met: HashMap<usize, bool>,
    untraced: HashSet<usize>,
    left_out: HashMap<usize, LeftOut>,
    links: HashMap<usize, Vec<Link>>,
}

impl Runner {
    /// Follow the row `row` of `step`, counted from 0. As with `ask`, longer work goes on and the answer says `running`.
    pub fn trace(
        self: &Arc<Self>,
        plan: &Plan,
        step: &str,
        row: u64,
        wait: Duration,
    ) -> Result<Trace, StepError> {
        check(plan)?;
        let Some(here) = plan.steps.iter().position(|s| same(&s.name, step)) else {
            return Err(StepError::new(step, "There is no such step."));
        };
        // Those that follow from it, and all that these need.
        let mut after = HashSet::from([here]);
        for (n, step) in plan.steps.iter().enumerate() {
            let reads = |m: &usize| step.needs.iter().any(|need| same(need, &plan.steps[*m].name));
            if after.iter().any(reads) {
                after.insert(n);
            }
        }
        let names: Vec<&str> = after.iter().map(|n| plan.steps[*n].name.as_str()).collect();
        let mut plan = part(plan, &names);
        // A plan with the same steps is the same question, whatever they are for.
        plan.steps.iter_mut().for_each(|step| step.save = None);
        let (step, about) =
            (plan.steps.iter().position(|s| same(&s.name, step)), format!("{here} {row}"));
        let step = step.unwrap_or_default();
        let work = move |side: &Runner, asked: &Question<Trace>| {
            side.followed(&asked.job, &asked.plans[0], step, row)
        };
        let answer = self.side()?.question(|r| &r.traces, "trace", &[&plan], about, wait, work)?;
        Ok(answer.unwrap_or(Trace { state: State::Running, error: None, at: None, steps: vec![] }))
    }

    fn followed(&self, asked: &Job, plan: &Plan, here: usize, row: u64) -> Result<Trace, Stop> {
        let error = match self.bring(&asked.part(plan.clone()), false, &mut vec![]) {
            Ok(_) => None,
            Err(Stop::Failed(error)) => Some(error),
            Err(stop) => return Err(stop),
        };
        let set = self.set(plan)?;
        let mut made = Vec::new();
        for want in self.wants(plan, &set, Sure::Glance)? {
            let print = want.print.filter(|print| self.made(print).is_some());
            if let Some(print) = &print {
                self.write_one(print);
            }
            made.push(print.and_then(|print| self.store.made(&print)));
        }
        let name = &plan.steps[here].name;
        let Some(rows) = &made[here] else {
            return Err(Stop::Failed(
                error.unwrap_or_else(|| StepError::new(name, "This step has no rows now.")),
            ));
        };
        if row >= rows.count {
            return Err(Stop::Failed(StepError::new(name, "This step has no such row any more.")));
        }
        let at = Some(rows.at);
        let said = |said: Said| Stop::Failed(plain(name, &said));
        let session = self.session("trace").map_err(said)?;
        let mut tracer = Tracer {
            session,
            plan,
            made,
            aggregates: HashSet::new(),
            numbered: Value::Null,
            forms: vec![],
            met: HashMap::new(),
            untraced: HashSet::new(),
            left_out: HashMap::new(),
            links: HashMap::new(),
        };
        tracer.prepare(self, |session| set_all(session, &set)).map_err(said)?;
        let steps = tracer.follow(asked, here, row).map_err(said)?;
        let Some(steps) = steps else { return Err(Stop::Stopped) };
        let state = if error.is_some() { State::Failed } else { State::Ready };
        Ok(Trace { state, error, at, steps })
    }
}

impl Tracer<'_> {
    fn prepare(
        &mut self,
        runner: &Runner,
        settings: impl FnOnce(&mut Session) -> Result<(), Said>,
    ) -> Result<(), Said> {
        settings(&mut self.session)?;
        for (n, made) in self.made.iter().enumerate() {
            let Some(made) = made else { continue };
            self.session.ask(&attach(&runner.store.rows(&made.print), &format!("w{n}")))?;
            self.session.ask(&format!(
                "create temp view {} as select *, {} as {} from w{n}.t",
                name(&self.plan.steps[n].name),
                number(made),
                row_of(n)
            ))?;
        }
        let known = "select distinct lower(function_name) as n from duckdb_functions() \
                     where function_type = 'aggregate'";
        let known = self.session.ask(known)?;
        self.aggregates =
            known.iter().filter_map(|row| Some(row["n"].as_str()?.to_string())).collect();
        let forms = format!("{FORMS} from (select *, row_number() over () - 1 as n from x) as x");
        if let Some(mut tree) = tree(&mut self.session, &forms)? {
            let node = &mut tree["statements"][0]["node"];
            self.numbered = node["from_table"].take();
            self.forms = node["select_list"].as_array().cloned().unwrap_or_default();
        }
        Ok(())
    }

    /// `None` when it was stopped.
    fn follow(
        &mut self,
        asked: &Job,
        here: usize,
        row: u64,
    ) -> Result<Option<Vec<Followed>>, Said> {
        self.session.ask(&format!("create temp table s{here} as select {row}::bigint as id"))?;
        self.met.insert(here, true);
        for n in (0..=here).rev() {
            if asked.stopped() {
                return Ok(None);
            }
            if self.met.contains_key(&n) {
                self.back(n)?;
            }
        }
        let mut after = HashSet::from([here]);
        for n in here + 1..self.plan.steps.len() {
            if asked.stopped() {
                return Ok(None);
            }
            let from: Vec<usize> =
                self.needs(n).into_iter().filter(|m| after.contains(m)).collect();
            if !from.is_empty() && self.on(n, &from)? {
                after.insert(n);
            }
        }
        let mut steps = Vec::new();
        for n in 0..self.plan.steps.len() {
            let known = self.met.contains_key(&n)
                || self.untraced.contains(&n)
                || self.left_out.contains_key(&n);
            if known {
                steps.push(self.found(n, here)?);
            }
        }
        Ok(Some(steps))
    }

    /// The steps that step `n` reads.
    fn needs(&self, n: usize) -> Vec<usize> {
        let needs = &self.plan.steps[n].needs;
        (0..n).filter(|m| needs.iter().any(|need| same(need, &self.plan.steps[*m].name))).collect()
    }

    /// Those whose rows or values are in its rows. Any other is only asked in a condition.
    fn sources(&self, n: usize, links: &[Link]) -> HashSet<usize> {
        let query = links.first().filter(|link| !link.parts.is_empty());
        let inputs = query.map(|link| link.inputs.iter().chain(&link.lost).chain(&link.values));
        inputs.map_or(self.needs(n).into_iter().collect(), |all| all.copied().collect())
    }

    /// The number under which the file of step `n` counts as an input.
    fn file(&self, n: usize) -> usize {
        self.plan.steps.len() + n
    }

    fn found(&mut self, n: usize, here: usize) -> Result<Followed, Said> {
        let step = &self.plan.steps[n];
        let made = self.made[n].as_ref();
        let mut found = Followed {
            step: step.name.clone(),
            place: match n.cmp(&here) {
                std::cmp::Ordering::Less => Where::Before,
                std::cmp::Ordering::Equal => Where::Here,
                std::cmp::Ordering::Greater => Where::After,
            },
            count: 0,
            columns: made
                .map(|m| m.columns.iter().map(|c| c.name.clone()).collect())
                .unwrap_or_default(),
            rows: vec![],
            sure: self.met.get(&n).copied().unwrap_or(false) || self.left_out.contains_key(&n),
            files: vec![],
            left_out: self.left_out.get(&n).cloned(),
            untraced: None,
        };
        if self.untraced.contains(&n) {
            found.untraced = Some(match made {
                None => "This step has not run.".into(),
                Some(_) => {
                    "Its rows could not be matched with those of the steps beside it.".into()
                }
            });
        }
        let (Some(made), true) = (made, self.met.contains_key(&n)) else { return Ok(found) };
        found.count = count(&mut self.session, &format!("select count(*) as n from s{n}"))?;
        let values: Vec<String> =
            made.columns.iter().map(|c| format!("t.{}::varchar", name(&c.name))).collect();
        let rows = self.session.ask(&format!(
            "select __at as id, to_json([{}]) as r from (select *, {} as __at from w{n}.t) t \
             where __at in (from s{n}) order by __at limit {ROWS}",
            values.join(", "),
            number(made)
        ))?;
        found.rows = rows
            .iter()
            .map(|row| TraceRow {
                row: row["id"].as_u64().unwrap_or_default(),
                values: match &row["r"] {
                    Value::String(text) => serde_json::from_str(text).unwrap_or_default(),
                    list => serde_json::from_value(list.clone()).unwrap_or_default(),
                },
            })
            .collect();
        if n <= here && (!step.reads.is_empty() || step.reads_unclear) {
            let file = self.file(n);
            for input in &made.inputs {
                let mut one =
                    TraceFile { file: input.path.replace('\\', "/"), rows: vec![], count: None };
                if self.met.contains_key(&file) {
                    let all = format!("select count(*) as n from s{file}");
                    one.count = Some(count(&mut self.session, &all)?);
                    let first = format!("select id + 1 as n from s{file} order by id limit {ROWS}");
                    let first = self.session.ask(&first)?;
                    one.rows = first.iter().filter_map(|row| row["n"].as_u64()).collect();
                }
                found.files.push(one);
            }
        }
        Ok(found)
    }

    /// The rows of step `n` as `id` and `c<n>`.
    fn rows(&self, n: usize, columns: &[usize]) -> String {
        let Some(made) = &self.made[n] else { return String::new() };
        let all = columns.iter().map(|c| format!(", {} as c{c}", name(&made.columns[*c].name)));
        format!("(select {} as id{} from w{n}.t)", number(made), all.collect::<String>())
    }

    /// Find the rows that those of step `n` were made from.
    fn back(&mut self, n: usize) -> Result<(), Said> {
        self.link(n)?;
        let links = self.links.remove(&n).unwrap_or_default();
        let sure = self.met.get(&n).copied().unwrap_or(false);
        let mut open = self.sources(n, &links);
        let every = self.made[n].as_ref().map_or(0, |made| made.count);
        let has = count(&mut self.session, &format!("select count(*) as n from s{n}"))?;
        for link in &links {
            // When all rows are asked for and none was left out, there is nothing to match.
            let all = format!("select count(*) as n from ({})", link.sql);
            let all = link.one_to_one && has == every && count(&mut self.session, &all)? == every;
            let (eq, list) = (equal(&link.columns, "x", "v"), list(&link.columns, ""));
            let some = if link.columns.is_empty() { "1 as one".into() } else { list.clone() };
            let rows = self.rows(n, &link.columns);
            if !all {
                self.session.ask(&format!(
                    "create or replace temp table v as \
                     select distinct {some} from {rows} where id in (from s{n})"
                ))?;
            }
            let ways = if all {
                link.sql.clone()
            } else if link.one_to_one {
                format!("{} where id in (from s{n})", in_order(link, &rows, "v"))
            } else {
                format!("select x.* from ({}) x semi join v on {eq}", link.sql)
            };
            self.session.ask(&format!("create or replace temp table p as {ways}"))?;
            let unclear = !all && self.unclear(link, &rows)?;
            for input in &link.inputs {
                open.remove(input);
                let exact = sure && link.sure && !unclear;
                let is_new = !self.met.contains_key(input);
                if is_new {
                    self.session.ask(&format!("create temp table s{input} (id bigint)"))?;
                }
                self.session.ask(&format!(
                    "insert into s{input} select r{input} from p where r{input} is not null \
                     except select id from s{input}"
                ))?;
                let some =
                    count(&mut self.session, &format!("select count(*) as n from s{input}"))?;
                if some == 0 && !link.sure {
                    // Nothing was found by names, which does not mean that there is nothing.
                    self.session.ask(&format!("drop table s{input}"))?;
                    if *input < self.plan.steps.len() {
                        self.untraced.insert(*input);
                    }
                    continue;
                }
                let was = self.met.get(input).copied().unwrap_or(true);
                self.met.insert(*input, was && exact);
                self.untraced.remove(input);
            }
        }
        for input in open {
            if !self.met.contains_key(&input) {
                self.untraced.insert(input);
            }
        }
        self.links.insert(n, links);
        Ok(())
    }

    /// Find the rows of step `n` that were made from those of the steps `from`. Says whether there are any.
    fn on(&mut self, n: usize, from: &[usize]) -> Result<bool, Said> {
        if self.made[n].is_none() {
            self.untraced.insert(n);
            return Ok(false);
        }
        self.link(n)?;
        let links = self.links.remove(&n).unwrap_or_default();
        let sources = self.sources(n, &links);
        let from: Vec<usize> = from.iter().filter(|m| sources.contains(m)).copied().collect();
        if from.is_empty() {
            self.links.insert(n, links);
            return Ok(false);
        }
        self.session.ask(&format!("create temp table s{n} (id bigint)"))?;
        let (mut sure, mut followed) = (true, HashSet::new());
        let mut why = None;
        for link in &links {
            let mine: Vec<usize> =
                from.iter().filter(|m| link.inputs.contains(m)).copied().collect();
            if mine.is_empty() {
                continue;
            }
            let of_mine: Vec<String> =
                mine.iter().map(|m| format!("r{m} in (from s{m})")).collect();
            let of_mine = of_mine.join(" or ");
            self.session.ask(&format!(
                "create or replace temp table v as select * from ({}) where {of_mine}",
                link.sql
            ))?;
            let rows = self.rows(n, &link.columns);
            let found = if link.one_to_one {
                format!("select id from ({}) where {of_mine}", in_order(link, &rows, "v"))
            } else {
                let eq = equal(&link.columns, "x", "v");
                format!("select x.id from {rows} x semi join v on {eq}")
            };
            self.session.ask(&format!("insert into s{n} {found} except select id from s{n}"))?;
            followed.extend(mine.iter().copied());
            sure &= link.sure
                && !self.unclear(link, &rows)?
                && mine.iter().all(|m| self.met.get(m) == Some(&true));
            if link.sure && why.is_none() {
                why = Some(self.why(n, link, &of_mine)?);
            }
        }
        self.links.insert(n, links);
        if count(&mut self.session, &format!("select count(*) as n from s{n}"))? > 0 {
            self.met.insert(n, sure && followed.len() == from.len());
            return Ok(true);
        }
        self.session.ask(&format!("drop table s{n}"))?;
        match why.filter(|_| sure && followed.len() == from.len()) {
            Some(why) => {
                self.left_out.insert(n, why);
            }
            None => {
                self.untraced.insert(n);
            }
        }
        Ok(false)
    }

    /// Whether rows that are not the same can have been taken for each other, going by the values in `v`.
    fn unclear(&mut self, link: &Link, rows: &str) -> Result<bool, Said> {
        if !link.one_to_one || !link.parts.iter().any(|part| part.late) {
            return Ok(false);
        }
        let (eq, list) = (equal(&link.columns, "x", "v"), list(&link.columns, "x."));
        let some = if list.is_empty() { "1".into() } else { format!("({list})") };
        let more = format!(
            "select count(*) - count(distinct {some}) as n from {rows} x semi join v on {eq}"
        );
        Ok(count(&mut self.session, &more)? > 0)
    }

    /// Why the rows in `v` or none at all came through. Only read when none did.
    fn why(&mut self, n: usize, link: &Link, of_mine: &str) -> Result<LeftOut, Said> {
        let sql = &self.plan.steps[n].sql;
        let other = LeftOut { why: Why::Other, condition: None };
        let filter = |place: Option<(usize, usize)>| {
            let condition = place.and_then(|(from, to)| whole(sql, from, to));
            condition.map(|c| LeftOut { why: Why::Filter, condition: Some(c.trim().into()) })
        };
        if count(&mut self.session, "select count(*) as n from v")? > 0 {
            let latest = link.parts.iter().find_map(|part| part.latest);
            return Ok(filter(latest).unwrap_or(other));
        }
        let open = format!("select count(*) as n from ({}) where {of_mine}", link.open);
        if count(&mut self.session, &open)? > 0 {
            let condition = link.parts.iter().find_map(|part| part.condition);
            return Ok(filter(condition).unwrap_or(other));
        }
        let joins = link.parts.iter().any(|part| part.joins);
        Ok(if joins { LeftOut { why: Why::Join, condition: None } } else { other })
    }

    /// Work out how step `n` follows from what it reads.
    fn link(&mut self, n: usize) -> Result<(), Said> {
        if self.links.contains_key(&n) {
            return Ok(());
        }
        let mut links: Vec<Link> = self.by_query(n)?.into_iter().collect();
        let lost = match links.first() {
            Some(link) => link.lost.iter().copied().collect(),
            None => self.needs(n),
        };
        links.extend(lost.into_iter().filter_map(|input| self.by_names(n, input)));
        self.links.insert(n, links);
        Ok(())
    }

    fn by_query(&mut self, n: usize) -> Result<Option<Link>, Said> {
        let (plan, Some(made)) = (self.plan, self.made[n].clone()) else { return Ok(None) };
        let step = &plan.steps[n];
        let steps: HashMap<String, (usize, HashSet<String>)> = self
            .needs(n)
            .into_iter()
            .filter_map(|m| {
                let columns = &self.made[m].as_ref()?.columns;
                let columns = columns.iter().map(|c| c.name.to_lowercase()).collect();
                Some((plan.steps[m].name.to_lowercase(), (m, columns)))
            })
            .collect();
        let Some(query) = tree(&mut self.session, &step.sql)? else { return Ok(None) };
        let file = self.file(n);
        let one_file = made.inputs.len() == 1 && made.inputs[0].bytes < FILE;
        let numbered = one_file.then(|| {
            let mut around = self.numbered.clone();
            around["subquery"]["node"]["select_list"][1]["alias"] = row_of(file).into();
            around
        });
        let columns: Vec<String> = made.columns.iter().map(|c| c.name.clone()).collect();
        let is_number = |c: &usize| kind(&made.columns[*c].kind) == Kind::Number;
        let known = Known {
            steps: &steps,
            file: Some(file),
            aggregates: &self.aggregates,
            numbered,
            inexact: (0..columns.len()).filter(is_number).collect(),
            forms: &self.forms,
        };
        let Some(lineage) = lineage::read(&query, &columns, &known) else { return Ok(None) };
        let link = self.link_of(lineage)?;
        // A tree that cannot be turned back, or names that are not there after all.
        let Some(link) = link else { return Ok(None) };
        match self.session.ask(&format!("select * from ({}) limit 0", link.sql)) {
            Err(said) if self.session.dead => Err(said),
            Err(_) => Ok(None),
            Ok(_) => Ok(Some(link)),
        }
    }

    fn link_of(&mut self, lineage: Lineage) -> Result<Option<Link>, Said> {
        let Lineage { parts, one_to_one, sure, lost, values } = lineage;
        let has = |part: &Ways, c: &usize| part.columns.contains(c) || part.empty.contains(c);
        let all: HashSet<usize> = parts.iter().flat_map(|p| p.columns.iter().copied()).collect();
        let mut columns: Vec<usize> =
            all.into_iter().filter(|c| parts.iter().all(|part| has(part, c))).collect();
        columns.sort_unstable();
        let mut inputs: Vec<usize> = parts.iter().flat_map(|p| p.inputs.keys().copied()).collect();
        inputs.sort_unstable();
        inputs.dedup();
        if inputs.is_empty() {
            return Ok(None);
        }
        let mut whole = [Vec::new(), Vec::new()];
        for (k, part) in parts.iter().enumerate() {
            let mut open = part.tree.clone();
            open["statements"][0]["node"]["where_clause"] = Value::Null;
            for (whole, tree) in whole.iter_mut().zip([&part.tree, &open]) {
                let ask = format!("select json_deserialize_sql({}) as q", text(&tree.to_string()));
                let sql = match self.session.ask(&ask) {
                    Err(said) if self.session.dead => return Err(said),
                    Err(_) => return Ok(None),
                    Ok(rows) => rows.first().and_then(|row| Some(row["q"].as_str()?.to_string())),
                };
                let Some(sql) = sql else { return Ok(None) };
                let columns = columns.iter().map(|c| match part.columns.contains(c) {
                    true => format!(", __e{c} as c{c}"),
                    false => format!(", null as c{c}"),
                });
                let rows = inputs.iter().map(|i| match part.inputs.get(i) {
                    Some(false) => format!(", {} as r{i}", row_of(*i)),
                    // Lists come side by side, and one without rows must not take the way with it.
                    Some(true) => {
                        let list = row_of(*i);
                        format!(", unnest(if(len({list}) > 0, {list}, [null])) as r{i}")
                    }
                    None => format!(", null::bigint as r{i}"),
                });
                let list: String = columns.chain(rows).collect();
                whole.push(format!("select {k} as k{list} from ({sql}\n)"));
            }
        }
        let [sql, open] = whole.map(|parts| parts.join(" union all "));
        Ok(Some(Link { sql, open, columns, inputs, one_to_one, sure, parts, lost, values }))
    }

    /// Without a query that can be followed: rows that have the same values under the same names.
    fn by_names(&self, n: usize, input: usize) -> Option<Link> {
        let (mine, theirs) = (self.made[n].as_ref()?, self.made[input].as_ref()?);
        let mut columns = Vec::new();
        let mut list = String::new();
        for (c, column) in mine.columns.iter().enumerate() {
            // Amounts are often added up under the same name.
            let amount = matches!(kind(&column.kind), Kind::Decimal | Kind::Number);
            let same = theirs.columns.iter().find(|t| same(&t.name, &column.name));
            if let Some(same) = same.filter(|t| t.kind == column.kind && !amount) {
                columns.push(c);
                list.push_str(&format!(", {} as c{c}", name(&same.name)));
            }
        }
        if columns.is_empty() {
            return None;
        }
        let sql = format!("select 0 as k{list}, {} as r{input} from w{input}.t", number(theirs));
        Some(Link {
            open: sql.clone(),
            sql,
            columns,
            inputs: vec![input],
            one_to_one: false,
            sure: false,
            parts: vec![],
            lost: HashSet::new(),
            values: HashSet::new(),
        })
    }
}

/// The place of a row in its file, counted from 0, which is the order in which `ask` shows them.
fn number(made: &Made) -> &'static str {
    match made.columns.iter().any(|c| c.name.eq_ignore_ascii_case("rowid")) {
        true => "row_number() over () - 1",
        false => "rowid",
    }
}

/// `sql[from..to]` with the brackets that were opened before it or closed after it.
fn whole(sql: &str, mut from: usize, mut to: usize) -> Option<&str> {
    loop {
        let text = sql.get(from..to)?;
        let (mut open, mut missing) = (0, 0);
        for c in text.chars() {
            match c {
                '(' => open += 1,
                ')' if open == 0 => missing += 1,
                ')' => open -= 1,
                _ => {}
            }
        }
        let before = sql[..from].trim_end();
        let after = sql[to..].trim_start();
        if missing > 0 && before.ends_with('(') {
            from = before.len() - 1;
        } else if open > 0 && after.starts_with(')') {
            to = sql.len() - after.len() + 1;
        } else {
            return Some(text);
        }
    }
}

/// How DuckDB reads a query. `None` when it does not give that.
fn tree(session: &mut Session, sql: &str) -> Result<Option<Value>, Said> {
    match session.ask(&format!("select json_serialize_sql({}) as j", text(sql))) {
        Err(said) if session.dead => Err(said),
        Err(_) => Ok(None),
        Ok(rows) => Ok(rows.first().map(|row| match &row["j"] {
            Value::String(text) => serde_json::from_str(text).unwrap_or_default(),
            tree => tree.clone(),
        })),
    }
}

fn count(session: &mut Session, sql: &str) -> Result<u64, Said> {
    Ok(session.ask(sql)?.first().and_then(|row| row["n"].as_u64()).unwrap_or_default())
}

fn list(columns: &[usize], of: &str) -> String {
    columns.iter().map(|c| format!("{of}c{c}")).collect::<Vec<_>>().join(", ")
}

fn equal(columns: &[usize], one: &str, other: &str) -> String {
    let all = columns.iter().map(|c| format!("{one}.c{c} is not distinct from {other}.c{c}"));
    let all: Vec<String> = all.collect();
    if all.is_empty() { "true".into() } else { all.join(" and ") }
}

/// Rows of a step beside the ways that made them, for the values in `v`. Equal ones go together in their order.
fn in_order(link: &Link, rows: &str, v: &str) -> String {
    let eq = equal(&link.columns, "x", v);
    let by = match link.columns.is_empty() {
        true => String::new(),
        false => format!("partition by {}", list(&link.columns, "x.")),
    };
    let inputs: Vec<String> = link.inputs.iter().map(|i| format!("x.r{i}")).collect();
    format!(
        "select * from (select d.id, l.* from \
         (select x.*, row_number() over ({by} order by x.id) as n from {rows} x semi join {v} on {eq}) d join \
         (select x.*, row_number() over ({by} order by x.k, {}) as n from ({}) x semi join {v} on {eq}) l \
         on {} and d.n = l.n)",
        inputs.join(", "),
        link.sql,
        equal(&link.columns, "d", "l")
    )
}
