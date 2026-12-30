//! Which places of a picture are taken, so that labels keep clear of marks and of each other.

use std::collections::HashMap;

use crate::Area;

/// The side of the squares that areas are filed under. Only those near a label are looked at.
const SIDE: f64 = 16.0;

/// What takes a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum By {
    /// The column of a series at a category.
    Column(usize, usize),
    /// The line or a dot of a series.
    Line(usize),
    Label,
}

#[derive(Default)]
pub struct Taken {
    squares: HashMap<(i32, i32), Vec<(By, Area)>>,
}

impl Taken {
    pub fn take(&mut self, by: By, area: Area) {
        for square in squares(area) {
            self.squares.entry(square).or_default().push((by, area));
        }
    }

    /// Whether something that `counts` lies under an area.
    pub fn hits(&self, area: Area, counts: impl Fn(By) -> bool) -> bool {
        let over = |other: &Area| {
            area.left < other.right + 1.0
                && other.left < area.right + 1.0
                && area.top < other.bottom
                && other.top < area.bottom
        };
        squares(area)
            .filter_map(|square| self.squares.get(&square))
            .flatten()
            .any(|(by, other)| over(other) && counts(*by))
    }
}

fn squares(area: Area) -> impl Iterator<Item = (i32, i32)> {
    let at = |place: f64| (place / SIDE).floor() as i32;
    // A label keeps one pixel away from its neighbours, which may be filed in the next square.
    let rows = at(area.top)..=at(area.bottom);
    (at(area.left - 1.0)..=at(area.right + 1.0))
        .flat_map(move |x| rows.clone().map(move |y| (x, y)))
}
