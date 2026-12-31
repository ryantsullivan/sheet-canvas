//! What moves when one plan takes the place of another. Both run, neither hands anything over.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use step_plan::{Plan, Step};

use crate::blame::StepError;
use crate::duck::{Said, Session};
use crate::query::name;
use crate::results::{Kind, kind};
use crate::run::{Job, Runner, State, Stop, Want, attach, check, part, plain, same};
use crate::side::Question;
use crate::store::{Column, Made, Sure};

/// What would move if the plan `now` took the place of the plan `was`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Comparison {
    /// `ready`, `running`, or `failed` when a plan could not run to its end. What did run is compared all the same.
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was_error: Option<StepError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now_error: Option<StepError>,
    /// The steps whose query is another one, and the results, checks and last steps that follow from them, in run
    /// order. Steps that give the same rows by the same way are not here.
    pub steps: Vec<StepMoves>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StepMoves {
    pub step: String,
    /// Its name in the first plan, when it has another one now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub named_before: Option<String>,
    /// Whether anything is different: a row, a column, or whether it runs. Not the order of its rows.
    pub moves: bool,
    /// Why it runs on one side only, or on none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was_error: Option<StepError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now_error: Option<StepError>,
    /// How many rows it has. `None` when it is not in that plan, or has not run there.
    pub was: Option<u64>,
    pub now: Option<u64>,
    /// Any row of it fails the run, so it fails now when `now` is over 0.
    pub check: bool,
    pub added: u64,
    pub removed: u64,
    /// Rows that `matched_by` finds on both sides, with other values.
    pub changed: u64,
    /// The columns that say which rows belong together, since each of their values stands in one row only. Empty when
    /// there are none. Then whole rows are compared, and a changed one counts as one removed and one added.
    pub matched_by: Vec<String>,
    pub new_columns: Vec<String>,
    pub gone_columns: Vec<String>,
    /// The columns that both sides have, which are those of `rows`.
    pub columns: Vec<String>,
    /// The first rows that differ: the changed ones, then the removed, then the added.
    pub rows: Vec<Moved>,
    /// The columns whose sum is another one.
    pub totals: Vec<Total>,
}

type Row = Vec<Option<String>>;

/// One row, on the sides that have it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Moved {
    pub was: Option<Row>,
    pub now: Option<Row>,
    /// Which values of a changed row are others, by their place in `columns`.
    pub changed: Vec<usize>,
}

impl Moved {
    fn one(was: Option<Row>, now: Option<Row>) -> Moved {
        let changed = match (&was, &now) {
            (Some(was), Some(now)) => {
                (0..now.len()).filter(|n| was.get(*n) != now.get(*n)).collect()
            }
            _ => vec![],
        };
        Moved { was, now, changed }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Total {
    pub column: String,
    pub was: Option<String>,
    pub now: Option<String>,
}

/// How many rows are shown for a step.
const ROWS: u64 = 20;
impl Runner {
    /// What would move if `now` took the place of `was`. Work that takes longer than `wait` goes on, and the answer says
    /// `running`: ask again. Under the same `name`, other plans stop the work for the earlier ones.
    ///
    /// `renamed` has steps that got another name, as the earlier one and the later one.
    ///
    /// It has a DuckDB of its own, so that nobody waits for it, and changes neither results nor what `ask` shows.
    pub fn compare(
        self: &Arc<Self>,
        name: &str,
        was: &Plan,
        now: &Plan,
        renamed: &[(String, String)],
        wait: Duration,
    ) -> Result<Comparison, StepError> {
        check(was)?;
        check(now)?;
        let empty = |state| Comparison { state, was_error: None, now_error: None, steps: vec![] };
        if was == now {
            return Ok(empty(State::Ready));
        }
        let renamed = renamed.to_vec();
        let about = format!("{renamed:?}");
        let work = move |side: &Runner, asked: &Question<Comparison>| {
            side.matched(&asked.job, &asked.plans[0], &asked.plans[1], &renamed)
        };
        let answer =
            self.side()?.question(|r| &r.comparisons, name, &[was, now], about, wait, work)?;
        Ok(answer.unwrap_or_else(|| empty(State::Running)))
    }

    fn matched(
        &self,
        asked: &Job,
        was: &Plan,
        now: &Plan,
        renamed: &[(String, String)],
    ) -> Result<Comparison, Stop> {
        let mut wants = Vec::new();
        for plan in [was, now] {
            let set = self.set(plan)?;
            wants.push(by_name(plan, self.wants(plan, &set, Sure::Read)?));
        }
        let pairs = worth_it(was, now, renamed, &wants);
        let mut errors = [None, None];
        for (n, plan) in [was, now].into_iter().enumerate() {
            let names: Vec<&str> =
                pairs.iter().filter_map(|p| Some(p[n].as_ref()?.name.as_str())).collect();
            match self.bring(&asked.part(part(plan, &names)), false, &mut vec![]) {
                Ok(_) => {}
                Err(Stop::Failed(error)) => errors[n] = Some(error),
                Err(stop) => return Err(stop),
            }
            // An unclear path is known only now.
            let set = self.set(plan)?;
            wants[n] = by_name(plan, self.wants(plan, &set, Sure::Glance)?);
        }
        let [was_error, now_error] = errors;
        let mut moves = Vec::new();
        for pair in &pairs {
            if asked.stopped() {
                return Err(Stop::Stopped);
            }
            let made = |n: usize| {
                let print = wants[n].get(&pair[n].as_ref()?.name.to_lowercase())?.print.as_ref()?;
                self.made(print)?;
                self.write_one(print);
                self.store.made(print)
            };
            let (before, after) = (made(0), made(1));
            let [old, new] = pair;
            let Some(step) = new.as_ref().or(old.as_ref()) else { continue };
            let error = |error: &Option<StepError>, side: &Option<Step>| {
                error.clone().filter(|e| side.as_ref().is_some_and(|s| same(&s.name, &e.step)))
            };
            let mut found = StepMoves {
                step: step.name.clone(),
                named_before: old.as_ref().map(|s| s.name.clone()).filter(|old| *old != step.name),
                was_error: error(&was_error, old),
                now_error: error(&now_error, new),
                was: before.as_ref().map(|m| m.count),
                now: after.as_ref().map(|m| m.count),
                check: step.must_be_empty,
                ..StepMoves::default()
            };
            if let (Some(before), Some(after)) = (&before, &after) {
                if before.print != after.print {
                    self.desk(|desk| self.differ(desk, before, after, &mut found))
                        .map_err(|said| plain(&step.name, &said))?;
                }
            } else if let Some(only) = before.as_ref().or(after.as_ref()) {
                found.columns = only.columns.iter().map(|c| c.name.clone()).collect();
                let rows = self.read(only, 0, ROWS).map_err(|said| plain(&step.name, &said))?;
                let is_new = after.is_some();
                (found.added, found.removed) =
                    if is_new { (only.count, 0) } else { (0, only.count) };
                let rows = rows.into_iter().map(|row| match is_new {
                    true => Moved::one(None, Some(row)),
                    false => Moved::one(Some(row), None),
                });
                found.rows = rows.collect();
            }
            found.moves = found.added + found.removed + found.changed > 0
                || before.is_some() != after.is_some()
                || !found.new_columns.is_empty()
                || !found.gone_columns.is_empty();
            moves.push(found);
        }
        let failed = was_error.is_some() || now_error.is_some();
        let state = if failed { State::Failed } else { State::Ready };
        Ok(Comparison { state, was_error, now_error, steps: moves })
    }

    fn differ(
        &self,
        desk: &mut Session,
        before: &Made,
        after: &Made,
        found: &mut StepMoves,
    ) -> Result<(), Said> {
        desk.ask(&attach(&self.store.rows(&before.print), "was_file"))?;
        let done = desk
            .ask(&attach(&self.store.rows(&after.print), "now_file"))
            .and_then(|_| tell_apart(desk, before, after, found));
        for left in [
            "drop table if exists temp.gone",
            "drop table if exists temp.came",
            "detach database if exists was_file",
            "detach database if exists now_file",
        ] {
            if desk.ask(left).is_err() {
                desk.dead = true;
            }
        }
        done
    }
}

fn by_name(plan: &Plan, wants: Vec<Want>) -> HashMap<String, Want> {
    plan.steps.iter().map(|s| s.name.to_lowercase()).zip(wants).collect()
}

/// The steps to compare, as they were and as they are now.
fn worth_it(
    was: &Plan,
    now: &Plan,
    renamed: &[(String, String)],
    wants: &[HashMap<String, Want>],
) -> Vec<[Option<Step>; 2]> {
    let print = |n: usize, step: &Step| wants[n].get(&step.name.to_lowercase())?.print.clone();
    let step = |plan: &Plan, name: &str| plan.steps.iter().find(|s| same(&s.name, name)).cloned();
    let end = |plan: &Plan, step: &Step| {
        let is_read = plan.steps.iter().any(|s| s.needs.iter().any(|n| same(n, &step.name)));
        step.result || step.must_be_empty || !is_read
    };
    let old_of = |new: &Step| {
        let renamed = renamed.iter().find(|(_, to)| same(to, &new.name));
        step(was, renamed.map_or(new.name.as_str(), |(from, _)| from))
    };
    let mut pairs = Vec::new();
    let mut met = Vec::new();
    for new in &now.steps {
        let old = old_of(new);
        met.extend(old.iter().map(|s| s.name.to_lowercase()));
        let moved = old.as_ref().is_none_or(|old| {
            let prints = (print(0, old), print(1, new));
            prints.0.is_none() || prints.0 != prints.1 || old.must_be_empty != new.must_be_empty
        });
        let edited = old.as_ref().is_none_or(|old| old.sql != new.sql);
        if moved && (edited || end(now, new) || old.as_ref().is_some_and(|old| end(was, old))) {
            pairs.push([old, Some(new.clone())]);
        }
    }
    let gone = was.steps.iter().filter(|s| !met.contains(&s.name.to_lowercase()));
    pairs.extend(gone.map(|old| [Some(old.clone()), None]));
    pairs
}

/// A column that can be added up. A sum of numbers that name things, or of shares, says nothing.
fn adds_up(column: &Column) -> bool {
    const NOT: [&str; 22] = [
        "id", "no", "nr", "num", "number", "code", "year", "month", "week", "day", "line", "row",
        "rank", "price", "rate", "ratio", "share", "percent", "pct", "average", "avg", "age",
    ];
    let number = matches!(kind(&column.kind), Kind::Whole | Kind::Decimal | Kind::Number);
    let lower = column.name.to_lowercase();
    number && !lower.split(|c: char| !c.is_alphanumeric()).any(|word| NOT.contains(&word))
}

/// `value` with the last few digits of a `DOUBLE` left out, which depend on the order in which it was added up.
fn steady(value: &str, of: &str) -> String {
    match kind(of) {
        Kind::Number => format!(
            "case when {value} = 0 or not isfinite({value}) then {value}::double \
             else round({value}::double, 12 - ceil(log10(abs({value}::double)))::integer) end"
        ),
        _ => value.to_string(),
    }
}

fn tell_apart(
    desk: &mut Session,
    before: &Made,
    after: &Made,
    found: &mut StepMoves,
) -> Result<(), Said> {
    let of = |made: &Made, column: &Column| {
        made.columns.iter().find(|c| same(&c.name, &column.name)).cloned()
    };
    let both: Vec<(Column, Column)> =
        after.columns.iter().filter_map(|c| Some((of(before, c)?, c.clone()))).collect();
    let names = |all: &[Column], but: &Made| {
        let gone = all.iter().filter(|c| of(but, c).is_none());
        gone.map(|c| c.name.clone()).collect()
    };
    found.new_columns = names(&after.columns, before);
    found.gone_columns = names(&before.columns, after);
    found.columns = both.iter().map(|(_, now)| now.name.clone()).collect();
    if both.is_empty() {
        (found.removed, found.added) = (before.count, after.count);
        return Ok(());
    }
    // Two kinds of numbers compare well. Any other two types only as text.
    let number = |c: &Column| matches!(kind(&c.kind), Kind::Whole | Kind::Decimal | Kind::Number);
    let list = |side: usize| {
        let columns = both.iter().enumerate().map(|(n, (was, now))| {
            let mine = if side == 0 { was } else { now };
            let quoted = name(&mine.name);
            let value = match was.kind == now.kind || (number(was) && number(now)) {
                // A sum of decimals beside one of doubles.
                true if kind(&was.kind) == Kind::Number || kind(&now.kind) == Kind::Number => {
                    steady(&quoted, "DOUBLE")
                }
                true => quoted,
                false => format!("{quoted}::varchar"),
            };
            format!("{value} as c{n}")
        });
        columns.collect::<Vec<_>>().join(", ")
    };
    let (was, now) = (list(0), list(1));
    for (table, one, from, other, but) in [
        ("gone", &was, "was_file.t", &now, "now_file.t"),
        ("came", &now, "now_file.t", &was, "was_file.t"),
    ] {
        desk.ask(&format!(
            "create or replace temp table {table} as \
             select {one} from {from} except all select {other} from {but}"
        ))?;
    }
    let count = |desk: &mut Session, sql: &str| -> Result<u64, Said> {
        Ok(desk.ask(sql)?.first().and_then(|row| row["n"].as_u64()).unwrap_or_default())
    };
    let gone = count(desk, "select count(*) as n from temp.gone")?;
    let came = count(desk, "select count(*) as n from temp.came")?;

    if gone > 0 && came > 0 {
        let could: Vec<usize> = (0..both.len())
            .filter(|n| {
                let kind = kind(&both[*n].1.kind);
                !matches!(kind, Kind::Decimal | Kind::Number | Kind::Other)
            })
            .collect();
        let alone = could.iter().map(|n| vec![*n]);
        let first = (2..=could.len().min(6)).map(|to| could[..to].to_vec());
        for key in alone.chain(first) {
            let columns: Vec<String> = key.iter().map(|n| format!("c{n}")).collect();
            let columns = columns.join(", ");
            let whole = |side: &str, list: &str| format!("(select {list} from {side}.t)");
            let mut fits = true;
            // The rows that differ are fewer, and rule most out.
            for from in [
                "temp.gone".to_string(),
                "temp.came".into(),
                whole("was_file", &was),
                whole("now_file", &now),
            ] {
                let sql = format!(
                    "select (count(*) = count(distinct row({columns})))::integer as n from {from}"
                );
                if count(desk, &sql)? == 0 {
                    fits = false;
                    break;
                }
            }
            if fits {
                found.matched_by = key.iter().map(|n| both[*n].1.name.clone()).collect();
                let on = key.iter().map(|n| format!("g.c{n} is not distinct from n.c{n}"));
                let on = on.collect::<Vec<_>>().join(" and ");
                return finish(desk, &both, found, (gone, came), Some(&on));
            }
        }
    }
    finish(desk, &both, found, (gone, came), None)
}

fn finish(
    desk: &mut Session,
    both: &[(Column, Column)],
    found: &mut StepMoves,
    (gone, came): (u64, u64),
    on: Option<&str>,
) -> Result<(), Said> {
    let list = |of: &str| {
        let all = (0..both.len()).map(|n| format!("{of}.c{n}::varchar"));
        format!("to_json([{}])", all.collect::<Vec<_>>().join(", "))
    };
    let row = |value: &Value| -> Option<Row> {
        match value {
            Value::Null => None,
            Value::String(text) => serde_json::from_str(text).ok(),
            list => serde_json::from_value(list.clone()).ok(),
        }
    };
    let mut asks = Vec::new();
    let (was, now) = (list("g"), list("n"));
    if let Some(on) = on {
        let count = format!("select count(*) as n from temp.gone g join temp.came n on {on}");
        let count = desk.ask(&count)?;
        found.changed = count.first().and_then(|row| row["n"].as_u64()).unwrap_or_default();
        let from = format!("from temp.gone g join temp.came n on {on}");
        asks.push(format!("select {was} as was, {now} as now {from} order by n.*"));
        asks.push(format!(
            "select {was} as was, null as now from temp.gone g anti join temp.came n on {on} order by g.*"
        ));
        asks.push(format!(
            "select null as was, {now} as now from temp.came n anti join temp.gone g on {on} order by n.*"
        ));
    } else {
        asks.push(format!("select {was} as was, null as now from temp.gone g order by g.*"));
        asks.push(format!("select null as was, {now} as now from temp.came n order by n.*"));
    }
    (found.removed, found.added) = (gone - found.changed, came - found.changed);
    // Some of each kind, also when there are many changed ones.
    let share = ROWS as usize / asks.len();
    for (n, ask) in asks.iter().enumerate() {
        let most = share * (n + 1) - found.rows.len();
        for one in desk.ask(&format!("{ask} limit {most}"))? {
            found.rows.push(Moved::one(row(&one["was"]), row(&one["now"])));
        }
    }

    let sums: Vec<&(Column, Column)> = both
        .iter()
        .filter(|(was, now)| adds_up(was) && adds_up(now) && !found.matched_by.contains(&now.name))
        .collect();
    if sums.is_empty() || gone + came == 0 {
        return Ok(());
    }
    let mut sides = Vec::new();
    for (n, file) in ["was_file", "now_file"].into_iter().enumerate() {
        let all = sums.iter().enumerate().map(|(i, pair)| {
            let column = if n == 0 { &pair.0 } else { &pair.1 };
            let sum = format!("sum({})", name(&column.name));
            format!("({})::varchar as s{i}", steady(&sum, &column.kind))
        });
        let all: Vec<String> = all.collect();
        sides.push(desk.ask(&format!("select {} from {file}.t", all.join(", ")))?);
    }
    for (i, (_, now)) in sums.iter().enumerate() {
        let sum = |side: usize| {
            let row = sides[side].first()?;
            row[format!("s{i}")].as_str().map(str::to_string)
        };
        let (was, now_sum) = (sum(0), sum(1));
        if was != now_sum {
            found.totals.push(Total { column: now.name.clone(), was, now: now_sum });
        }
    }
    Ok(())
}
