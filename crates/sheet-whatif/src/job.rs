//! Goal seek and the ranking of inputs for the page, a few calculations at a time: they run where the
//! page draws and takes in what is typed, and each calculation can take a while in a large workbook.

use serde_json::Value;
use sheet_live::{Refused, Session};
use sheet_model::CellValue;
use sheet_model::calc::CellRef;

use crate::goal::Seeking;
use crate::probe::{Point, Probe};
use crate::sensitivity::Ranking;
use crate::{Desk, refuse};

enum Work {
    Rank { ranking: Ranking, probe: Probe, points: Vec<Point>, found: Vec<Vec<CellValue>> },
    Goal(Box<Seeking>),
}

/// Something that is worked out step by step, on the workbook as it was when it began.
pub struct Job {
    version: String,
    work: Work,
}

fn cell(session: &Session, key: &str) -> Result<CellRef, Refused> {
    let at = session.cell_at(key);
    let at = at.and_then(|(sheet, cell)| Some(CellRef { sheet: session.index(&sheet)?, cell }));
    at.ok_or_else(|| Refused("This cell is not in the workbook any more.".into()))
}

impl Job {
    /// Ranks the inputs behind an output by how far it moves when each changes by a share. Cells are
    /// named by their keys.
    pub fn rank(session: &Session, output: &str, by: f64) -> Result<Self, Refused> {
        let desk = Desk::new(session);
        let ranking = Ranking::behind(&desk, cell(session, output)?, by)?;
        let probe = Probe::new(session, &ranking.inputs, &[ranking.output])?;
        let points = ranking.points();
        let work = Work::Rank { ranking, probe, points, found: Vec::new() };
        Ok(Self { version: session.version(), work })
    }

    /// Looks for the value of an input at which an output reaches the goal.
    pub fn goal(session: &Session, output: &str, goal: f64, input: &str) -> Result<Self, Refused> {
        let desk = Desk::to_cite(session);
        let input = cell(session, input)?;
        let input = desk.number(&desk.model.graph.cell_address(input))?;
        let seeking = Seeking::new(&desk, input, cell(session, output)?, goal, None)?;
        Ok(Self { version: session.version(), work: Work::Goal(Box::new(seeking)) })
    }

    /// Goes on by one calculation. The answer once there is one, and none before.
    pub fn step(&mut self, session: &Session) -> Result<Option<Value>, Refused> {
        if session.version() != self.version {
            return refuse("The workbook has changed since.");
        }
        let desk = || Desk::to_cite(session).for_page();
        match &mut self.work {
            Work::Rank { ranking, probe, points, found } => {
                if let Some(point) = points.get(found.len()) {
                    found.push(probe.at(point)?);
                    return Ok(None);
                }
                Ok(Some(ranking.answer(&desk(), found)))
            }
            Work::Goal(seeking) => match seeking.run(1)? {
                Some(sought) => seeking.answer(&desk(), sought).map(Some),
                None => Ok(None),
            },
        }
    }
}
