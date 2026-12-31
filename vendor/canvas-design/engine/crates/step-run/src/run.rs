use std::collections::{HashMap, HashSet};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use step_plan::{Plan, Step};

use crate::blame::{self, Place, StepError};
use crate::compare::Comparison;
use crate::duck::{DUCKDB, Killer, Options, Said, Session};
use crate::query::{self, name, text};
use crate::results::{self, Handed, Missing};
use crate::save::{self, Saved};
use crate::side::Questions;
use crate::store::{self, Column, Input, Made, Store, Sure, print};
use crate::trace::Trace;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// The rows are those of the step as it is now.
    Ready,
    /// It is being worked out.
    Running,
    /// There are rows, and the step or something it follows from has changed since.
    Old,
    Failed,
    /// There were never any rows.
    None,
}

/// The first rows of a step.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Answer {
    pub state: State,
    /// What there is to show, which are the last good rows unless the state is `ready`.
    pub columns: Vec<Column>,
    /// Each value as DuckDB writes it as text, and `null` for a missing one.
    pub rows: Vec<Vec<Option<String>>>,
    pub count: Option<u64>,
    pub at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<StepError>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StepState {
    pub step: String,
    pub state: State,
    pub count: Option<u64>,
    pub at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<StepError>,
    /// Why its result cannot be handed over, whatever its rows are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Outcome {
    /// Every result was handed over. If not, none was, and the last good ones are where they were.
    pub ok: bool,
    /// Someone stopped it.
    pub stopped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<StepError>,
    /// Steps that must return no rows and did.
    pub failed_checks: Vec<FailedCheck>,
    /// The steps that were worked out. The others had not changed.
    pub ran: Vec<String>,
    pub results: Vec<Handed>,
    /// The files that people open.
    pub saved: Vec<Saved>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FailedCheck {
    pub step: String,
    pub count: u64,
    pub columns: Vec<Column>,
    /// The first of the rows it found, written as in [`Answer`].
    pub rows: Vec<Vec<Option<String>>>,
}

/// How many rows a failed check shows.
const SHOWN: u64 = 10;

/// The value of a setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Set {
    pub name: String,
    sql: String,
    kind: String,
    pub value: Option<String>,
}

#[cfg(test)]
impl Set {
    pub fn of(name: &str, value: Option<&str>) -> Set {
        let value = value.map(str::to_string);
        Set { name: name.into(), sql: String::new(), kind: String::new(), value }
    }
}

/// What a step should be made from now.
#[derive(Clone, Debug)]
pub(crate) struct Want {
    /// The print of its rows. `None` when that takes reading a file.
    pub print: Option<String>,
    /// The same without the files that DuckDB has to name, for a step with an unclear path.
    base: String,
    pub inputs: Vec<Input>,
}

pub(crate) enum Stop {
    Stopped,
    /// Something changed underneath. Start over.
    Again(StepError),
    Failed(StepError),
}

impl From<StepError> for Stop {
    fn from(error: StepError) -> Stop {
        Stop::Failed(error)
    }
}

pub(crate) struct Job {
    id: u64,
    pub plan: Plan,
    stop: Arc<AtomicBool>,
    done: Mutex<Option<Result<(), StepError>>>,
    ended: Condvar,
}

impl Job {
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Another part of the same work, which stops with it.
    pub fn part(&self, plan: Plan) -> Job {
        Job {
            id: self.id,
            plan,
            stop: self.stop.clone(),
            done: Mutex::default(),
            ended: Condvar::new(),
        }
    }
}

/// The step that DuckDB is busy with.
struct Now {
    job: u64,
    step: String,
    shape: String,
    killer: Killer,
}

/// The session that makes rows, and what it has open.
struct Work {
    session: Session,
    open: HashSet<String>,
    views: HashMap<String, String>,
    set: Vec<Set>,
}

pub struct Runner {
    pub(crate) options: Options,
    pub(crate) store: Store,
    /// Makes rows. It can be busy for long.
    work: Mutex<Option<Work>>,
    /// Answers short questions meanwhile.
    desk: Mutex<Option<Session>>,
    now: Mutex<Option<Now>>,
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    running: Mutex<Option<Arc<Job>>>,
    failed: Mutex<HashMap<String, (StepError, Instant)>>,
    /// Rows that only the session that made them has so far, by their print. They are in its table `m<print>`.
    light: Mutex<HashMap<String, Made>>,
    /// How many jobs are under way. Writing rows down waits for them.
    busy: AtomicU64,
    ids: AtomicU64,
    used: Mutex<Instant>,
    /// Works for questions that are not about what `ask` shows. It has the same store.
    side: Mutex<Option<Arc<Runner>>>,
    /// This is one.
    is_side: bool,
    pub(crate) comparisons: Questions<Comparison>,
    pub(crate) traces: Questions<Trace>,
    /// Held by the question that the side works on.
    pub(crate) turn: Mutex<()>,
}

/// How many bytes a step reads before its rows are packed.
const PACK_FROM: u64 = 512 << 20;
/// Steps with up to this many rows are held in memory first and written after the answer.
const LIGHT: u64 = 5_000_000;

pub(crate) fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub(crate) fn disk(step: &str, err: &io::Error) -> StepError {
    StepError { passing: true, ..StepError::new(step, err.to_string()) }
}

pub(crate) fn plain(step: &str, said: &Said) -> StepError {
    StepError { at: None, ..blame::read(step, "", said, 0) }
}

/// The part of a plan that `steps` follow from.
pub(crate) fn part(plan: &Plan, steps: &[&str]) -> Plan {
    let mut wanted: Vec<bool> =
        plan.steps.iter().map(|s| steps.iter().any(|w| same(w, &s.name))).collect();
    for i in (0..plan.steps.len()).rev() {
        if wanted[i] {
            for j in 0..i {
                wanted[j] |= plan.steps[i].needs.iter().any(|n| same(n, &plan.steps[j].name));
            }
        }
    }
    let mut kept = wanted.iter();
    let mut plan = plan.clone();
    plan.steps.retain(|_| *kept.next().unwrap_or(&false));
    // What a step is for does not change its rows.
    for step in &mut plan.steps {
        step.must_be_empty = false;
        step.result = false;
        step.save = None;
    }
    plan
}

pub(crate) fn check(plan: &Plan) -> Result<(), StepError> {
    if plan.version != step_plan::VERSION {
        return Err(StepError::new(
            "",
            format!("This cannot run a plan of version {}.", plan.version),
        ));
    }
    for (i, step) in plan.steps.iter().enumerate() {
        if plan.steps[..i].iter().any(|s| same(&s.name, &step.name)) {
            return Err(StepError::new(&step.name, "Two steps have this name."));
        }
        for need in &step.needs {
            if !plan.steps[..i].iter().any(|s| same(&s.name, need)) {
                let message = format!("It reads {need}, and no step above it has that name.");
                return Err(StepError::new(&step.name, message));
            }
        }
    }
    Ok(())
}

/// Prints of the queries alone, to see whether work under way is still wanted.
fn shapes(plan: &Plan) -> HashMap<String, String> {
    let settings = format!("{:?}", plan.settings);
    let mut shapes = HashMap::new();
    for step in &plan.steps {
        let needs: Vec<&String> =
            step.needs.iter().filter_map(|n| shapes.get(&n.to_lowercase())).collect();
        let shape = print(&[&step.sql, &settings, &format!("{needs:?}")]);
        shapes.insert(step.name.to_lowercase(), shape);
    }
    shapes
}

impl Runner {
    pub fn open(options: Options) -> io::Result<Arc<Runner>> {
        Runner::open_as(options, false)
    }

    /// The one that works for other questions, opened when it is first needed.
    pub(crate) fn side(&self) -> Result<Arc<Runner>, StepError> {
        let mut side = hold(&self.side);
        if let Some(side) = side.as_ref() {
            return Ok(side.clone());
        }
        let mut options = self.options.clone();
        // Two may work at once, and each would take most of the memory.
        options.memory.get_or_insert("40%".into());
        let opened = Runner::open_as(options, true).map_err(|err| disk("", &err))?;
        Ok(side.insert(opened).clone())
    }

    fn open_as(options: Options, is_side: bool) -> io::Result<Arc<Runner>> {
        let mut options = options;
        // DuckDB compares whole paths.
        for folder in
            [&mut options.root, &mut options.store, &mut options.results, &mut options.files]
        {
            std::fs::create_dir_all(&folder)?;
            *folder = plain_path(std::fs::canonicalize(&folder)?);
        }
        let store = Store::open(&options.store)?;
        // In case a program ended while it handed over. If a file is still in the way, the next run says so.
        let _ = store.locked(|| results::finish(&options));
        let runner = Arc::new(Runner {
            options,
            store,
            work: Mutex::default(),
            desk: Mutex::default(),
            now: Mutex::default(),
            jobs: Mutex::default(),
            running: Mutex::default(),
            failed: Mutex::default(),
            light: Mutex::default(),
            busy: AtomicU64::new(0),
            ids: AtomicU64::new(1),
            used: Mutex::new(Instant::now()),
            side: Mutex::default(),
            is_side,
            comparisons: Mutex::default(),
            traces: Mutex::default(),
            turn: Mutex::default(),
        });
        let watched = Arc::downgrade(&runner);
        std::thread::spawn(move || {
            while let Some(runner) = watched.upgrade() {
                runner.rest();
                drop(runner);
                std::thread::sleep(Duration::from_secs(20));
            }
        });
        Ok(runner)
    }

    /// Let DuckDB go when nobody asked for a while. It holds on to memory, and starts again in an instant.
    fn rest(&self) {
        if hold(&self.used).elapsed() < Duration::from_secs(120) {
            return;
        }
        if let Ok(mut work) = self.work.try_lock() {
            work.take();
            hold(&self.light).clear();
        }
        if let Ok(mut desk) = self.desk.try_lock() {
            desk.take();
        }
    }

    pub(crate) fn session(&self, of: &str) -> Result<Session, Said> {
        Session::open(&self.options, &self.store.spare(&format!("spill-{of}")))
    }

    /// Ask the session for short questions.
    pub(crate) fn desk<T>(
        &self,
        ask: impl FnOnce(&mut Session) -> Result<T, Said>,
    ) -> Result<T, Said> {
        *hold(&self.used) = Instant::now();
        let mut desk = hold(&self.desk);
        let mut session = match desk.take().filter(|s| !s.dead) {
            Some(session) => session,
            None => self.session("desk")?,
        };
        let answer = ask(&mut session);
        if !session.dead {
            *desk = Some(session);
        }
        answer
    }

    /// The first rows of `step`, brought up to date. Work that takes longer than `wait` goes on, and the answer
    /// says `running`: ask again. A changed plan stops the work for the earlier question about the same step.
    pub fn ask(
        self: &Arc<Self>,
        plan: &Plan,
        step: &str,
        from: u64,
        rows: u64,
        wait: Duration,
    ) -> Result<Answer, StepError> {
        check(plan)?;
        let Some(step) = plan.steps.iter().find(|s| same(&s.name, step)) else {
            return Err(StepError::new(step, "There is no such step."));
        };
        let step = step.name.as_str();
        let plan = part(plan, &[step]);
        if let Some(answer) = self.at_once(&plan, step, from, rows, Sure::Read)? {
            return Ok(answer);
        }
        let job = self.job(&plan, step);
        let ended = {
            let done = hold(&job.done);
            let waited = job.ended.wait_timeout_while(done, wait, |done| done.is_none());
            waited.unwrap_or_else(PoisonError::into_inner).0.clone()
        };
        match ended {
            Some(Err(error)) => self.shown(step, from, rows, State::Failed, Some(error)),
            Some(Ok(())) if !job.stop.load(Ordering::SeqCst) => {
                match self.at_once(&plan, step, from, rows, Sure::Glance)? {
                    Some(answer) => Ok(answer),
                    // A file changed again just now.
                    None => self.shown(step, from, rows, State::Running, None),
                }
            }
            Some(Ok(())) => self.shown(step, from, rows, State::Old, None),
            None => self.shown(step, from, rows, State::Running, None),
        }
    }

    /// The answer, when it takes no work.
    fn at_once(
        &self,
        plan: &Plan,
        step: &str,
        from: u64,
        rows: u64,
        sure: Sure,
    ) -> Result<Option<Answer>, StepError> {
        // Big files are read by a job and not here.
        let sure = if sure == Sure::Read && self.small(plan) { Sure::Read } else { Sure::Glance };
        let set = self.set(plan)?;
        let wants = self.wants(plan, &set, sure)?;
        for want in &wants {
            if let Some(error) = want.print.as_ref().and_then(|p| self.known_failure(p)) {
                return self.shown(step, from, rows, State::Failed, Some(error)).map(Some);
            }
        }
        let print = wants.last().and_then(|w| w.print.as_ref());
        let Some(made) = print.and_then(|p| self.store.made(p)) else { return Ok(None) };
        let _ = self.store.set_last(step, &made.print);
        let rows = self.read(&made, from, rows).map_err(|said| plain(step, &said))?;
        Ok(Some(Answer {
            state: State::Ready,
            columns: made.columns,
            rows,
            count: Some(made.count),
            at: Some(made.at),
            error: None,
        }))
    }

    fn small(&self, plan: &Plan) -> bool {
        let reads = plan.steps.iter().flat_map(|s| &s.reads);
        let bytes =
            reads.map(|r| std::fs::metadata(self.options.root.join(r)).map_or(0, |m| m.len()));
        bytes.sum::<u64>() < 64 << 20
    }

    /// The last good rows, under another state.
    fn shown(
        &self,
        step: &str,
        from: u64,
        rows: u64,
        state: State,
        error: Option<StepError>,
    ) -> Result<Answer, StepError> {
        let last = self.store.last().get(&step.to_lowercase()).and_then(|p| self.store.made(p));
        let read = last.and_then(|made| Some((self.read(&made, from, rows).ok()?, made)));
        Ok(match read {
            Some((rows, made)) => Answer {
                state,
                columns: made.columns,
                rows,
                count: Some(made.count),
                at: Some(made.at),
                error,
            },
            None => Answer {
                state: if state == State::Old { State::None } else { state },
                columns: vec![],
                rows: vec![],
                count: None,
                at: None,
                error,
            },
        })
    }

    pub(crate) fn read(
        &self,
        made: &Made,
        from: u64,
        rows: u64,
    ) -> Result<Vec<Vec<Option<String>>>, Said> {
        if rows == 0 || from >= made.count {
            return Ok(vec![]);
        }
        let columns: Vec<String> =
            made.columns.iter().map(|c| format!("{}::varchar", name(&c.name))).collect();
        let some = if made.columns.iter().any(|c| c.name.eq_ignore_ascii_case("rowid")) {
            format!("limit {rows} offset {from}")
        } else {
            // Finds a place far down without reading what is above it.
            let to = from.saturating_add(rows).min(made.count);
            format!("where rowid >= {from} and rowid < {to} order by rowid")
        };
        let query = format!("select to_json([{}]) as r from shown.t {some}", columns.join(", "));
        let answer = self.desk(|desk| {
            desk.ask(&attach(&self.store.rows(&made.print), "shown"))
                .inspect_err(|_| self.store.forget(&made.print))?;
            let rows = desk.ask(&query);
            if desk.ask("detach shown").is_err() {
                desk.dead = true;
            }
            rows
        })?;
        let row = |row: Value| match &row["r"] {
            Value::String(text) => serde_json::from_str(text).unwrap_or_default(),
            list => serde_json::from_value(list.clone()).unwrap_or_default(),
        };
        Ok(answer.into_iter().map(row).collect())
    }

    /// Where every step stands, without running anything or reading a file.
    pub fn states(&self, plan: &Plan) -> Result<Vec<StepState>, StepError> {
        check(plan)?;
        let set = self.set(plan)?;
        let wants = self.wants(plan, &set, Sure::Glance)?;
        let last = self.store.last();
        let now = hold(&self.now).as_ref().map(|now| now.step.clone());
        // Also a step that was asked for while DuckDB still starts, or is busy with another.
        let asked: HashSet<String> = hold(&self.jobs)
            .iter()
            .filter(|(_, job)| !job.stop.load(Ordering::SeqCst))
            .map(|(step, _)| step.clone())
            .collect();
        let refused = self.refused(plan, Some(&set))?;
        let states = plan.steps.iter().zip(wants).map(|(step, want)| {
            let made = want.print.as_ref().and_then(|p| self.made(p));
            let error = want.print.as_ref().and_then(|p| self.known_failure(p));
            let running = asked.contains(&step.name.to_lowercase())
                || now.as_deref().is_some_and(|n| same(n, &step.name));
            let old = || last.get(&step.name.to_lowercase()).and_then(|p| self.store.made(p));
            let (state, made) = match (made, &error) {
                (Some(made), _) => (State::Ready, Some(made)),
                _ if running => (State::Running, old()),
                (None, Some(_)) => (State::Failed, old()),
                (None, None) => match old() {
                    Some(made) => (State::Old, Some(made)),
                    None => (State::None, None),
                },
            };
            StepState {
                step: step.name.clone(),
                state,
                count: made.as_ref().map(|m| m.count),
                at: made.as_ref().map(|m| m.at),
                error: error.filter(|_| state == State::Failed),
                refused: refused.iter().find(|r| r.step == step.name).map(|r| r.message.clone()),
            }
        });
        Ok(states.collect())
    }

    /// The columns of a step without running it. `None` when they depend on the rows, as in some pivots.
    /// A mistake in the query shows here already.
    pub fn columns(&self, plan: &Plan, step: &str) -> Result<Option<Vec<Column>>, StepError> {
        check(plan)?;
        let plan = part(plan, &[step]);
        let Some(last) = plan.steps.last() else {
            return Err(StepError::new(step, "There is no such step."));
        };
        let set = self.set(&plan)?;
        let wants = self.wants(&plan, &set, Sure::Glance)?;
        let mut made: Vec<Option<Made>> =
            wants.iter().map(|w| w.print.as_ref().and_then(|p| self.made(p))).collect();
        if let Some(Some(made)) = made.pop() {
            return Ok(Some(made.columns));
        }
        made.push(None);
        let asked = self.desk(|desk| {
            let mut there = Vec::new();
            let answer = describe(desk, &plan, &set, &made, &mut there);
            for (kind, step) in there.iter().rev() {
                if desk.ask(&format!("drop {kind} {}", name(step))).is_err() {
                    desk.dead = true;
                }
            }
            Ok(answer)
        });
        asked.map_err(|said| plain(&last.name, &said))?
    }

    /// Bring every result and check up to date, and hand the results over, all of them or none.
    /// It blocks until that is done, or until `stop`.
    pub fn run(&self, plan: &Plan) -> Outcome {
        let mut outcome = Outcome {
            ok: false,
            stopped: false,
            error: None,
            failed_checks: vec![],
            ran: vec![],
            results: vec![],
            saved: vec![],
        };
        if let Err(error) = check(plan) {
            outcome.error = Some(error);
            return outcome;
        }
        // Said before any work, since nothing could be handed over after it.
        outcome.error = match self.refused(plan, None) {
            Ok(refused) => refused.into_iter().next(),
            Err(error) => Some(error),
        };
        if outcome.error.is_some() {
            return outcome;
        }
        let ends = plan.steps.iter().filter(|s| s.result || s.must_be_empty);
        let ends: Vec<&str> = ends.map(|s| s.name.as_str()).collect();
        let part = part(plan, &ends);
        let job = Arc::new(self.new_job(part));
        *hold(&self.running) = Some(job.clone());
        let done = self.bring(&job, true, &mut outcome.ran);
        match done.and_then(|(set, wants)| self.finish(plan, &job, &set, &wants, &mut outcome)) {
            Ok(()) => {}
            Err(Stop::Stopped) => outcome.stopped = true,
            Err(Stop::Failed(error) | Stop::Again(error)) => outcome.error = Some(error),
        }
        let mut running = hold(&self.running);
        if running.as_ref().is_some_and(|r| r.id == job.id) {
            *running = None;
        }
        outcome
    }

    /// What stands in the way of handing results over, whatever their rows are.
    fn refused(&self, plan: &Plan, set: Option<&[Set]>) -> Result<Vec<StepError>, StepError> {
        let mut all = results::refused(plan);
        if plan.steps.iter().any(|s| s.save.is_some()) {
            let all_set;
            let set = match set {
                Some(set) => set,
                None => {
                    all_set = self.set(plan)?;
                    &all_set
                }
            };
            all.extend(save::paths(plan, set, &self.options).1);
        }
        Ok(all)
    }

    fn finish(
        &self,
        plan: &Plan,
        job: &Job,
        set: &[Set],
        wants: &[Want],
        outcome: &mut Outcome,
    ) -> Result<(), Stop> {
        let mut made = HashMap::new();
        for (step, want) in job.plan.steps.iter().zip(wants) {
            let known = want.print.as_ref().and_then(|p| self.store.made(p));
            let known = known.ok_or_else(|| StepError::new(&step.name, "Its rows are gone."))?;
            made.insert(step.name.to_lowercase(), known);
        }
        for step in plan.steps.iter().filter(|s| s.must_be_empty) {
            let Some(made) = made.get(&step.name.to_lowercase()).filter(|m| m.count > 0) else {
                continue;
            };
            outcome.failed_checks.push(FailedCheck {
                step: step.name.clone(),
                count: made.count,
                columns: made.columns.clone(),
                rows: self.read(made, 0, SHOWN).map_err(|said| plain(&step.name, &said))?,
            });
        }
        if !outcome.failed_checks.is_empty() {
            return Ok(());
        }
        let (paths, wrong) = save::paths(plan, set, &self.options);
        if let Some(error) = wrong.into_iter().next() {
            return Err(Stop::Failed(error));
        }
        for step in &plan.steps {
            if let Some(path) = paths.get(&step.name.to_lowercase()) {
                save::not_read(&step.name, path, &made)?;
            }
        }
        let part = |step: &Step| self::part(plan, &[&step.name]);
        let results: Vec<results::Ready> = plan
            .steps
            .iter()
            .filter(|s| s.result)
            .filter_map(|s| {
                let plan = part(s);
                let mut inputs: Vec<Input> = Vec::new();
                for step in &plan.steps {
                    for input in &made.get(&step.name.to_lowercase())?.inputs {
                        if !inputs.contains(input) {
                            inputs.push(input.clone());
                        }
                    }
                }
                let key = s.name.to_lowercase();
                let save = paths.get(&key).cloned();
                Some(results::Ready { plan, made: made.get(&key)?, inputs, save })
            })
            .collect();
        let checks: Vec<&str> =
            plan.steps.iter().filter(|s| s.must_be_empty).map(|s| s.name.as_str()).collect();
        let mut work = hold(&self.work);
        let work = self.worker(&mut work).map_err(|said| plain("", &said))?;
        self.begin(job, "", "", work)?;
        let handed = results::hand_over(self, &mut work.session, &results, set, &checks);
        hold(&self.now).take();
        let stopped = job.stop.load(Ordering::SeqCst);
        (outcome.results, outcome.saved) = handed.map_err(|error| match stopped {
            true => Stop::Stopped,
            false => Stop::Failed(error),
        })?;
        outcome.ok = true;
        Ok(())
    }

    /// Stop the run, and whatever is being worked out to be shown.
    pub fn stop(&self) {
        let jobs: Vec<Arc<Job>> =
            hold(&self.jobs).values().chain(hold(&self.running).iter()).cloned().collect();
        for job in jobs {
            self.end(&job, &HashSet::new());
        }
        if let Some(side) = hold(&self.side).as_ref() {
            side.stop_questions();
        }
    }

    /// Whether a run is under way.
    pub fn is_running(&self) -> bool {
        hold(&self.running).is_some()
    }

    /// What was handed over the last time, and whether it still follows from `plan` as it is.
    pub fn results(&self, plan: &Plan) -> Result<Vec<Handed>, StepError> {
        check(plan)?;
        let set = self.set(plan)?;
        let wants = self.wants(plan, &set, Sure::Glance)?;
        let results = plan.steps.iter().zip(wants).filter(|(s, _)| s.result);
        let prints: HashMap<String, Option<String>> =
            results.map(|(s, w)| (s.name.to_lowercase(), w.print)).collect();
        let mut all =
            results::list(&self.options.results, &prints).map_err(|err| disk("", &err))?;
        all.retain(|r| self.options.only_these || r.state != results::State::Gone);
        Ok(all)
    }

    /// Why `step` has no result, or `None` when it has one, however old.
    pub fn missing(&self, plan: &Plan, step: &str) -> Option<Missing> {
        match plan.steps.iter().find(|s| same(&s.name, step)) {
            None => Some(Missing::NoStep),
            Some(step) if !step.result => Some(Missing::NotAResult),
            Some(step) if results::has(&self.options.results, &step.name) => None,
            Some(_) => Some(Missing::NotRun),
        }
    }

    fn known_failure(&self, print: &str) -> Option<StepError> {
        let failed = hold(&self.failed);
        let (error, at) = failed.get(print)?;
        (!error.passing || at.elapsed() < Duration::from_secs(3)).then(|| error.clone())
    }

    pub(crate) fn new_job(&self, plan: Plan) -> Job {
        Job {
            id: self.ids.fetch_add(1, Ordering::SeqCst),
            plan,
            stop: Arc::default(),
            done: Mutex::default(),
            ended: Condvar::new(),
        }
    }

    /// The work for a question, which is the one under way when it was asked before.
    fn job(self: &Arc<Self>, plan: &Plan, step: &str) -> Arc<Job> {
        let mut jobs = hold(&self.jobs);
        let key = step.to_lowercase();
        if let Some(job) = jobs.get(&key) {
            if job.plan == *plan && !job.stop.load(Ordering::SeqCst) {
                return job.clone();
            }
            let wanted = shapes(plan).into_values().collect();
            self.end(job, &wanted);
        }
        let job = Arc::new(self.new_job(plan.clone()));
        jobs.insert(key.clone(), job.clone());
        drop(jobs);
        let (runner, work) = (self.clone(), job.clone());
        std::thread::spawn(move || {
            let done = match runner.bring(&work, false, &mut vec![]) {
                Ok(_) | Err(Stop::Stopped) => Ok(()),
                Err(Stop::Failed(error) | Stop::Again(error)) => Err(error),
            };
            // First out of the list, so that whoever hears of the end and asks again starts anew.
            let mut jobs = hold(&runner.jobs);
            if jobs.get(&key).is_some_and(|j| j.id == work.id) {
                jobs.remove(&key);
            }
            drop(jobs);
            *hold(&work.done) = Some(done);
            work.ended.notify_all();
            runner.write_down();
        });
        job
    }

    /// Stop `job`. A step that is under way is let finish when it is one of `wanted`: its rows will be used.
    pub(crate) fn end(&self, job: &Job, wanted: &HashSet<String>) {
        job.stop.store(true, Ordering::SeqCst);
        if let Some(now) = hold(&self.now).as_ref()
            && now.job == job.id
            && !wanted.contains(&now.shape)
        {
            now.killer.kill();
        }
    }

    fn worker<'a>(&self, work: &'a mut Option<Work>) -> Result<&'a mut Work, Said> {
        if work.as_ref().is_none_or(|w| w.session.dead) {
            *work = None;
            hold(&self.light).clear();
            *work = Some(Work {
                session: self.session("work")?,
                open: HashSet::new(),
                views: HashMap::new(),
                set: vec![],
            });
        }
        work.as_mut().ok_or_else(Said::default)
    }

    /// Say what DuckDB will be busy with, so that it can be stopped.
    fn begin(&self, job: &Job, step: &str, shape: &str, work: &Work) -> Result<(), Stop> {
        let mut now = hold(&self.now);
        if job.stop.load(Ordering::SeqCst) {
            return Err(Stop::Stopped);
        }
        let killer = work.session.killer();
        *now = Some(Now { job: job.id, step: step.into(), shape: shape.into(), killer });
        Ok(())
    }

    /// Bring all steps of a job up to date, in order.
    pub(crate) fn bring(
        &self,
        job: &Job,
        all: bool,
        ran: &mut Vec<String>,
    ) -> Result<(Vec<Set>, Vec<Want>), Stop> {
        self.busy.fetch_add(1, Ordering::SeqCst);
        let done = self.bring_all(job, all, ran);
        self.busy.fetch_sub(1, Ordering::SeqCst);
        done
    }

    fn bring_all(
        &self,
        job: &Job,
        all: bool,
        ran: &mut Vec<String>,
    ) -> Result<(Vec<Set>, Vec<Want>), Stop> {
        let shapes = shapes(&job.plan);
        let mut tries = 0;
        let done = loop {
            match self.once(job, all, ran, &shapes) {
                Err(Stop::Again(error)) if tries < 4 => {
                    let _ = error;
                    tries += 1;
                }
                done => break done?,
            }
        };
        let needed: Vec<String> = done.1.iter().filter_map(|w| w.print.clone()).collect();
        if !self.is_side {
            for (step, print) in job.plan.steps.iter().zip(&needed) {
                self.store.set_last(&step.name, print).map_err(|err| disk(&step.name, &err))?;
            }
        }
        // Whoever asked reads the last one from its file, and a run hands over from files.
        for print in needed.iter().skip(if all { 0 } else { needed.len().saturating_sub(1) }) {
            self.write_one(print);
        }
        self.store.tidy(&needed, self.options.keep);
        Ok(done)
    }

    pub(crate) fn made(&self, print: &str) -> Option<Made> {
        hold(&self.light).get(print).cloned().or_else(|| self.store.made(print))
    }

    /// Write rows that are only in memory to their files.
    pub(crate) fn write_down(&self) {
        loop {
            let next = hold(&self.light).keys().next().cloned();
            let Some(print) = next else { return };
            while self.busy.load(Ordering::SeqCst) > 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.write_one(&print);
        }
    }

    pub(crate) fn write_one(&self, print: &str) {
        let mut work = hold(&self.work);
        if let Some(work) = work.as_mut() {
            self.write_with(work, print);
        }
        // Without a file they are made again when someone needs them.
        hold(&self.light).remove(print);
    }

    fn write_with(&self, work: &mut Work, print: &str) {
        let made = hold(&self.light).get(print).cloned();
        if let Some(made) = made {
            let file = self.store.spare("rows.duckdb");
            let _ = std::fs::remove_file(&file);
            let views: Vec<String> =
                work.views.iter().filter(|(_, p)| *p == print).map(|(v, _)| v.clone()).collect();
            let session = &mut work.session;
            let mut ask = |sql: &str| session.ask(sql);
            let wrote = ask("set force_compression = 'uncompressed'")
                .and_then(|_| ask(&attach_new(&file, "made")))
                .and_then(|_| ask(&format!("create table made.t as from main.m{print}")))
                .and_then(|_| ask("detach made"));
            // The file takes its place, also in what reads it.
            for view in &views {
                let _ = ask(&format!("drop view main.{}", name(view)));
            }
            let _ = ask(&format!("drop table main.m{print}"));
            work.views.retain(|_, p| p != print);
            if wrote.is_ok() {
                let _ = self.store.put(&file, &made);
            } else {
                let _ = work.session.tell("detach database if exists made");
                let _ = std::fs::remove_file(&file);
            }
            hold(&self.light).remove(print);
        }
    }

    fn once(
        &self,
        job: &Job,
        all: bool,
        ran: &mut Vec<String>,
        shapes: &HashMap<String, String>,
    ) -> Result<(Vec<Set>, Vec<Want>), Stop> {
        let plan = &job.plan;
        let set = self.set(plan)?;
        let mut wants = self.wants(plan, &set, Sure::Read)?;
        for i in 0..plan.steps.len() {
            if job.stop.load(Ordering::SeqCst) {
                return Err(Stop::Stopped);
            }
            let step = &plan.steps[i];
            let Some(print) = &wants[i].print else {
                return Err(Stop::Again(StepError::new(&step.name, "Its files keep changing.")));
            };
            // Only running it shows whether an unclear path leads to other files now.
            let unsure = all && step.reads_unclear && !ran.contains(&step.name);
            if self.made(print).is_some() && !unsure {
                continue;
            }
            if let Some(error) = self.known_failure(print).filter(|_| !all) {
                return Err(Stop::Failed(error));
            }
            let shape = &shapes[&step.name.to_lowercase()];
            let made = self.make(job, &set, &wants, i, shape);
            if let Err(Stop::Failed(error)) = &made {
                hold(&self.failed).insert(print.clone(), (error.clone(), Instant::now()));
            }
            made?;
            hold(&self.failed).remove(print);
            if !ran.contains(&step.name) {
                ran.push(step.name.clone());
            }
            if step.reads_unclear {
                // What it read is only known now that it ran, and later steps follow from that.
                wants = self.wants(plan, &set, Sure::Glance)?;
            }
        }
        let wants = self.wants(plan, &set, Sure::Glance)?;
        if wants.iter().any(|w| w.print.is_none()) {
            return Err(Stop::Again(StepError::new("", "The files keep changing.")));
        }
        Ok((set, wants))
    }

    /// Run one step and keep its rows.
    fn make(
        &self,
        job: &Job,
        set: &[Set],
        wants: &[Want],
        i: usize,
        shape: &str,
    ) -> Result<(), Stop> {
        let step = &job.plan.steps[i];
        query::whole(&step.sql).map_err(|why| StepError::new(&step.name, why))?;
        let mut work = hold(&self.work);
        let work = self.worker(&mut work).map_err(|said| plain(&step.name, &said))?;
        self.begin(job, &step.name, shape, work)?;
        let file = self.store.spare("rows.duckdb");
        let _ = std::fs::remove_file(&file);
        let made = self.make_with(work, &job.plan, set, wants, i, &file);
        hold(&self.now).take();
        if made.is_err() {
            if work.session.tell("detach database if exists made").is_err() {
                work.session.dead = true;
            }
            let _ = std::fs::remove_file(&file);
        }
        match made {
            Err(_) if job.stop.load(Ordering::SeqCst) => Err(Stop::Stopped),
            made => made,
        }
    }

    fn make_with(
        &self,
        work: &mut Work,
        plan: &Plan,
        set: &[Set],
        wants: &[Want],
        i: usize,
        file: &std::path::Path,
    ) -> Result<(), Stop> {
        let (step, want) = (&plan.steps[i], &wants[i]);
        let said = |said: Said| Stop::Failed(plain(&step.name, &said));
        let needs: Vec<(&Step, Made)> = plan.steps[..i]
            .iter()
            .zip(wants)
            .filter(|(s, _)| step.needs.iter().any(|n| same(n, &s.name)))
            .map(|(s, w)| Some((s, self.made(w.print.as_ref()?)?)))
            .collect::<Option<_>>()
            .ok_or_else(|| Stop::Again(StepError::new(&step.name, "Earlier rows are gone.")))?;
        self.lay_out(work, set, &needs).map_err(|said| Stop::Again(plain(&step.name, &said)))?;
        let session = &mut work.session;
        // Packing rows small takes longer than making them, which pays only when there are many.
        let rows =
            |made: &Made| std::fs::metadata(self.store.rows(&made.print)).map_or(0, |m| m.len());
        let from =
            needs.iter().map(|(_, made)| rows(made)).chain(want.inputs.iter().map(|i| i.bytes));
        let much = from.sum::<u64>() > PACK_FROM;
        let asked = i + 1 == plan.steps.len();
        let mut print = want.print.clone().unwrap_or_default();
        // Later steps read rows from memory, and the file is written when nobody waits.
        let light = !much && !asked && !step.reads_unclear;
        let table = if light { format!("main.m{print}") } else { "made.t".to_string() };
        if !light {
            let pack = if much { "auto" } else { "uncompressed" };
            session.ask(&format!("set force_compression = '{pack}'")).map_err(said)?;
            session.ask(&attach_new(file, "made")).map_err(said)?;
        }
        if step.reads_unclear {
            session.tell("call enable_logging('FileSystem', storage = 'memory')").map_err(said)?;
        }
        let before = format!("create or replace table {table} as\n");
        let statement = format!("{before}{}", step.sql);
        let mut done = session.ask(&statement);
        if done.as_ref().is_err_and(|said| said.kind == "Out of Memory") {
            // Each thread holds rows of its own. One at a time needs the least.
            session.ask("set threads = 1").map_err(said)?;
            done = session.ask(&statement);
            session.tell("reset threads").map_err(said)?;
        }
        let mut learned = None;
        if step.reads_unclear {
            let opened = session.ask(
                "select distinct regexp_extract(message, '\"path\":\"(.*?)\",\"op\":\"OPEN\"', 1) as p \
                 from duckdb_logs where message like '%\"op\":\"OPEN\"%' order by p",
            );
            session.tell("call disable_logging()").map_err(said)?;
            session.tell("call truncate_duckdb_logs()").map_err(said)?;
            let opened = opened.map_err(said)?;
            let paths = opened.iter().filter_map(|row| row["p"].as_str());
            learned = Some(paths.filter_map(|p| self.of_project(p)).collect::<Vec<String>>());
        }
        if let Err(said) = done {
            if said.message.contains("orrupt") {
                // The computer went down before the disk had it all. The rows can be made again.
                needs.iter().for_each(|(_, made)| self.store.forget(&made.print));
                return Err(Stop::Again(plain(&step.name, &said)));
            }
            let mut error = blame::read(&step.name, &step.sql, &said, before.len());
            if !session.dead {
                self.look_for(session, step, &needs, want, &mut error);
            }
            return Err(Stop::Failed(error));
        }
        let columns = described(session, &table).map_err(said)?;
        let count = session.ask(&format!("select count(*) as n from {table}")).map_err(said)?;
        let count = count.first().and_then(|row| row["n"].as_u64()).unwrap_or_default();
        if !light {
            // This also writes everything to the file.
            session.ask("detach made").map_err(said)?;
        }

        let failed = |err: io::Error| Stop::Failed(disk(&step.name, &err));
        let mut inputs = want.inputs.clone();
        if let Some(paths) = learned {
            // The files were opened before they were known, so their content is read only now.
            self.store.learn(&want.base, &paths).map_err(failed)?;
            for path in &paths {
                self.store.input(&self.options.root, path, Sure::Read).map_err(failed)?;
            }
            let after = self.wants(plan, set, Sure::Glance)?;
            print = after[i].print.clone().ok_or_else(|| changed(step))?;
            inputs = after[i].inputs.clone();
        } else {
            for input in &want.inputs {
                let after = self.store.input(&self.options.root, &input.path, Sure::Glance);
                if after.map_err(failed)?.as_ref() != Some(input) {
                    if light {
                        session.ask(&format!("drop table {table}")).map_err(said)?;
                    }
                    return Err(changed(step));
                }
            }
        }
        let made = Made { print, columns, count, at: store::now(), inputs };
        if light {
            let print = made.print.clone();
            hold(&self.light).insert(print.clone(), made);
            if count > LIGHT {
                self.write_with(work, &print);
            }
            return Ok(());
        }
        self.store.put(file, &made).map_err(failed)
    }

    /// Give the session the settings, and the earlier rows a step reads under their names, and no others.
    fn lay_out(&self, work: &mut Work, set: &[Set], needs: &[(&Step, Made)]) -> Result<(), Said> {
        let session = &mut work.session;
        if work.set != set {
            for old in &work.set {
                session.ask(&format!("reset variable {}", name(&old.name)))?;
            }
            work.set = vec![];
            set_all(session, set)?;
            work.set = set.to_vec();
        }
        let wanted: HashMap<String, String> =
            needs.iter().map(|(s, made)| (s.name.to_lowercase(), made.print.clone())).collect();
        let gone: Vec<String> =
            work.views.keys().filter(|v| !wanted.contains_key(*v)).cloned().collect();
        for view in gone {
            session.ask(&format!("drop view main.{}", name(&view)))?;
            work.views.remove(&view);
        }
        for (step, made) in needs {
            let key = step.name.to_lowercase();
            if work.views.get(&key) == Some(&made.print) {
                continue;
            }
            let light = hold(&self.light).contains_key(&made.print);
            if !light && !work.open.contains(&made.print) {
                let file = self.store.rows(&made.print);
                session
                    .ask(&attach(&file, &format!("r{}", made.print)))
                    .inspect_err(|_| self.store.forget(&made.print))?;
                work.open.insert(made.print.clone());
            }
            session.ask(&format!(
                "create or replace view main.{} as from {}",
                name(&step.name),
                if light { format!("main.m{}", made.print) } else { format!("r{}.t", made.print) }
            ))?;
            work.views.insert(key, made.print.clone());
        }
        let unused: Vec<String> =
            work.open.iter().filter(|p| !work.views.values().any(|v| v == *p)).cloned().collect();
        for print in unused {
            session.ask(&format!("detach r{print}"))?;
            work.open.remove(&print);
        }
        Ok(())
    }

    /// Find the row of a value that could not be converted.
    fn look_for(
        &self,
        session: &mut Session,
        step: &Step,
        needs: &[(&Step, Made)],
        want: &Want,
        error: &mut StepError,
    ) {
        const MOST: u64 = 200 << 20;
        let mut places: Vec<Place> = needs
            .iter()
            .map(|(s, made)| Place {
                step: Some(&s.name),
                file: None,
                from: format!("main.{}", name(&s.name)),
                columns: made.columns.clone(),
            })
            .collect();
        let ends = |path: &str, end: &str| path.to_lowercase().ends_with(end);
        for input in want.inputs.iter().filter(|i| i.bytes < MOST && ends(&i.path, ".csv")) {
            let from = format!("read_csv({}, all_varchar = true)", text(&input.path));
            if let Ok(columns) = described(session, &from) {
                places.push(Place { step: None, file: Some(&input.path), from, columns });
            }
        }
        blame::find(session, &step.sql, error, &places);
    }

    /// A path that DuckDB opened, when it is a file of the project and not one of ours.
    fn of_project(&self, opened: &str) -> Option<String> {
        let opened = opened.replace("\\\\", "\\");
        let whole = self.options.root.join(&opened);
        let inside = |folder: &PathBuf| whole.starts_with(folder);
        if inside(&self.options.store) || !inside(&self.options.root) || !whole.is_file() {
            return None;
        }
        let short = whole.strip_prefix(&self.options.root).ok()?;
        Some(short.to_string_lossy().into_owned())
    }

    /// The values of the settings.
    pub(crate) fn set(&self, plan: &Plan) -> Result<Vec<Set>, StepError> {
        if plan.settings.is_empty() {
            return Ok(vec![]);
        }
        let about = |setting: &str, message: &str| {
            StepError::new("", format!("The setting {setting} has no value. {message}"))
        };
        for setting in &plan.settings {
            query::whole(&setting.sql).map_err(|why| about(&setting.name, why))?;
        }
        let asked = self.desk(|desk| {
            let mut set = Vec::new();
            for setting in &plan.settings {
                let quoted = name(&setting.name);
                let by_name = text(&setting.name);
                let found =
                    desk.ask(&format!("set variable {quoted} = {}", setting.sql)).and_then(|_| {
                        desk.ask(&format!(
                            "select typeof(getvariable({by_name})) as kind, \
                             getvariable({by_name})::varchar as value"
                        ))
                    });
                let row = match found {
                    Ok(mut rows) if !rows.is_empty() => rows.remove(0),
                    Ok(_) => Value::Null,
                    Err(said) if desk.dead => return Err(said),
                    Err(said) => return Ok(Err(about(&setting.name, &plain("", &said).message))),
                };
                set.push(Set {
                    name: setting.name.clone(),
                    sql: setting.sql.clone(),
                    kind: row["kind"].as_str().unwrap_or_default().into(),
                    value: row["value"].as_str().map(str::to_string),
                });
            }
            Ok(Ok(set))
        });
        asked.map_err(|said| plain("", &said))?
    }

    /// What each step would be made from now.
    pub(crate) fn wants(
        &self,
        plan: &Plan,
        set: &[Set],
        sure: Sure,
    ) -> Result<Vec<Want>, StepError> {
        let mut wants: Vec<Want> = Vec::new();
        for step in &plan.steps {
            let mut inputs = Some(Vec::new());
            let mut paths = Vec::new();
            for read in &step.reads {
                paths.extend(self.files(read).map_err(|said| plain(&step.name, &said))?);
            }
            self.add_inputs(&mut inputs, &paths, step, sure)?;
            let used: Vec<String> = set
                .iter()
                .filter(|s| step.settings.iter().any(|n| same(n, &s.name)))
                .map(|s| format!("{:?}", (s.name.to_lowercase(), &s.kind, &s.value)))
                .collect();
            let needs: Option<Vec<(String, &String)>> = plan
                .steps
                .iter()
                .zip(&wants)
                .filter(|(s, _)| step.needs.iter().any(|n| same(n, &s.name)))
                .map(|(s, w)| Some((s.name.to_lowercase(), w.print.as_ref()?)))
                .collect();
            let base = match (&needs, &inputs) {
                (Some(needs), Some(inputs)) => Some(print(&[
                    "step-run 1",
                    DUCKDB,
                    &step.sql,
                    &format!("{used:?}"),
                    &format!("{needs:?}"),
                    &format!(
                        "{:?}",
                        inputs.iter().map(|i| (&i.path, &i.print)).collect::<Vec<_>>()
                    ),
                ])),
                _ => None,
            };
            let mut whole = base.clone();
            if let Some(base) = base.as_ref().filter(|_| step.reads_unclear) {
                let learned = self.store.learned(base);
                let known = learned.is_some();
                self.add_inputs(&mut inputs, &learned.unwrap_or_default(), step, sure)?;
                whole = inputs.as_ref().map(|i| print(&[base, &format!("{known} {i:?}")]));
            }
            wants.push(Want {
                print: whole,
                base: base.unwrap_or_default(),
                inputs: inputs.unwrap_or_default(),
            });
        }
        Ok(wants)
    }

    fn add_inputs(
        &self,
        inputs: &mut Option<Vec<Input>>,
        paths: &[String],
        step: &Step,
        sure: Sure,
    ) -> Result<(), StepError> {
        for path in paths {
            let input = self.store.input(&self.options.root, path, sure);
            let input = input.map_err(|err| disk(&step.name, &err))?;
            match (inputs.as_mut(), input) {
                (Some(all), Some(input)) if !all.contains(&input) => all.push(input),
                (Some(_), Some(_)) | (None, _) => {}
                (Some(_), None) => *inputs = None,
            }
        }
        Ok(())
    }

    /// The files that a path in a query stands for.
    fn files(&self, read: &str) -> Result<Vec<String>, Said> {
        if !read.contains(['*', '?', '[']) || self.options.root.join(read).is_file() {
            return Ok(vec![read.to_string()]);
        }
        let found = self.desk(|desk| {
            desk.ask(&format!("select file from glob({}) order by file", text(read)))
        })?;
        Ok(found.iter().filter_map(|row| row["file"].as_str()).map(str::to_string).collect())
    }
}

fn changed(step: &Step) -> Stop {
    Stop::Again(StepError::new(&step.name, "A file it reads changed while it ran."))
}

pub(crate) fn attach(file: &std::path::Path, as_name: &str) -> String {
    format!("attach {} as {as_name} (read_only)", text(&file.to_string_lossy()))
}

fn attach_new(file: &std::path::Path, as_name: &str) -> String {
    format!("attach {} as {as_name}", text(&file.to_string_lossy()))
}

pub(crate) fn set_all(session: &mut Session, set: &[Set]) -> Result<(), Said> {
    for set in set {
        // The value it had when the prints were made, which matters for something like `now()`.
        let value = match &set.value {
            Some(value) if set.kind == "VARCHAR" => text(value),
            Some(value) if !set.kind.contains('(') || set.kind.starts_with("DECIMAL") => {
                format!("{}::{}", text(value), set.kind)
            }
            _ => set.sql.clone(),
        };
        session.ask(&format!("set variable {} = {value}", name(&set.name)))?;
    }
    Ok(())
}

pub(crate) fn described(session: &mut Session, what: &str) -> Result<Vec<Column>, Said> {
    let rows = session.ask(&format!("describe from {what}"))?;
    let word = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_string();
    let column =
        |row: &Value| Column { name: word(row, "column_name"), kind: word(row, "column_type") };
    Ok(rows.iter().map(column).collect())
}

/// `there` collects what was made, to be dropped again.
fn describe<'a>(
    desk: &mut Session,
    plan: &'a Plan,
    set: &[Set],
    made: &[Option<Made>],
    there: &mut Vec<(&'static str, &'a str)>,
) -> Result<Option<Vec<Column>>, StepError> {
    set_all(desk, set).map_err(|said| plain("", &said))?;
    let mut columns = vec![];
    for (step, made) in plan.steps.iter().zip(made) {
        let quoted = name(&step.name);
        if let Some(made) = made {
            let all = made.columns.iter().map(|c| format!("{} {}", name(&c.name), c.kind));
            let all: Vec<String> = all.collect();
            desk.ask(&format!("create table {quoted} ({})", all.join(", ")))
                .map_err(|said| plain(&step.name, &said))?;
            there.push(("table", &step.name));
            continue;
        }
        query::whole(&step.sql).map_err(|why| StepError::new(&step.name, why))?;
        let before = format!("create view {quoted} as\n");
        match desk.ask(&format!("{before}{}", step.sql)) {
            Ok(_) => there.push(("view", &step.name)),
            Err(said) if said.message.to_lowercase().contains("pivot") => return Ok(None),
            Err(said) => return Err(blame::read(&step.name, &step.sql, &said, before.len())),
        }
        columns = described(desk, &quoted).map_err(|said| plain(&step.name, &said))?;
    }
    Ok(Some(columns))
}

/// Without the `\\?\` that Windows puts before a whole path, which DuckDB does not compare well.
fn plain_path(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(short) if !short.starts_with("UNC") => PathBuf::from(short),
        _ => path,
    }
}
