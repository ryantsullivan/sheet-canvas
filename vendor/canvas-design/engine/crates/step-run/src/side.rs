//! Longer questions about plans, beside the rows that a person looks at. The runner that answers them has a DuckDB of its
//! own and the same store, so nobody waits for them, and they change neither results nor what `ask` shows.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use step_plan::Plan;

use crate::blame::StepError;
use crate::run::{Job, Runner, Stop, hold};
use crate::store::Sure;

/// Questions of one kind, by the name under which each was asked.
pub(crate) type Questions<T> = Mutex<HashMap<String, Arc<Question<T>>>>;

pub(crate) struct Question<T> {
    pub plans: Vec<Plan>,
    /// What else it depends on.
    about: String,
    pub job: Job,
    done: Mutex<Option<Done<T>>>,
    ended: Condvar,
}

#[derive(Clone)]
struct Done<T> {
    /// What the rows of its plans were made from.
    prints: Vec<Option<String>>,
    answer: Result<T, StepError>,
}

/// How many answers of one kind are remembered.
const KEPT: usize = 30;

impl Runner {
    /// The answer to a question, or `None` when it takes longer than `wait`. The work goes on, and asking again finds it.
    /// Another question under the same `name` stops it. It is worked out again when a file has changed since.
    pub(crate) fn question<T: Clone + Send + 'static>(
        self: &Arc<Self>,
        questions: impl Fn(&Runner) -> &Questions<T> + Send + 'static,
        name: &str,
        plans: &[&Plan],
        about: String,
        wait: Duration,
        work: impl FnOnce(&Runner, &Question<T>) -> Result<T, Stop> + Send + 'static,
    ) -> Result<Option<T>, StepError> {
        let known = hold(questions(self)).get(name).cloned();
        let known = match known {
            Some(known) if self.holds(&known, plans, &about)? => Some(known),
            Some(known) => {
                self.end(&known.job, &Default::default());
                None
            }
            None => None,
        };
        let question = known.unwrap_or_else(|| {
            let question = Arc::new(Question {
                plans: plans.iter().map(|plan| (*plan).clone()).collect(),
                about,
                job: self.new_job(plans[0].clone()),
                done: Mutex::default(),
                ended: Condvar::new(),
            });
            let mut all = hold(questions(self));
            if all.len() >= KEPT {
                all.retain(|_, q| hold(&q.done).is_none());
            }
            all.insert(name.into(), question.clone());
            drop(all);
            let (runner, asked) = (self.clone(), question.clone());
            std::thread::spawn(move || {
                // One at a time, since each may take all processors.
                let turn = hold(&runner.turn);
                let answer = match asked.job.stopped() {
                    true => Err(Stop::Stopped),
                    false => work(&runner, &asked),
                };
                let answer = answer.map_err(|stop| match stop {
                    Stop::Stopped => StepError::new("", "This was stopped."),
                    Stop::Failed(error) | Stop::Again(error) => error,
                });
                let plans: Vec<&Plan> = asked.plans.iter().collect();
                let prints = runner.prints_of(&plans).unwrap_or_default();
                *hold(&asked.done) = Some(Done { prints, answer });
                asked.ended.notify_all();
                drop(turn);
                runner.write_down();
            });
            question
        });
        let done = hold(&question.done);
        let waited = question.ended.wait_timeout_while(done, wait, |done| done.is_none());
        let done = waited.unwrap_or_else(PoisonError::into_inner).0.clone();
        done.map(|done| done.answer).transpose()
    }

    /// Whether the work for `question`, or its answer, is good for this one too.
    fn holds<T: Clone>(
        &self,
        question: &Question<T>,
        plans: &[&Plan],
        about: &str,
    ) -> Result<bool, StepError> {
        let same = question.plans.iter().eq(plans.iter().copied()) && question.about == about;
        if !same || question.job.stopped() {
            return Ok(false);
        }
        let done = hold(&question.done).clone();
        Ok(match done {
            None => true,
            // A disk that was full may have room again.
            Some(Done { answer: Err(error), .. }) if error.passing => false,
            Some(done) => done.prints == self.prints_of(plans)?,
        })
    }

    fn prints_of(&self, plans: &[&Plan]) -> Result<Vec<Option<String>>, StepError> {
        let mut prints = Vec::new();
        for plan in plans {
            let set = self.set(plan)?;
            prints.extend(self.wants(plan, &set, Sure::Glance)?.into_iter().map(|w| w.print));
        }
        Ok(prints)
    }

    /// Stop every question that is under way.
    pub(crate) fn stop_questions(&self) {
        let compared = hold(&self.comparisons)
            .values()
            .map(|q| q.job.part(q.plans[0].clone()))
            .collect::<Vec<_>>();
        let traced =
            hold(&self.traces).values().map(|q| q.job.part(q.plans[0].clone())).collect::<Vec<_>>();
        for job in compared.iter().chain(&traced) {
            self.end(job, &Default::default());
        }
    }
}
