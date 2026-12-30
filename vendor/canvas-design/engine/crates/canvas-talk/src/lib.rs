//! Comments on a canvas, the same in every one: threads as files ([`Thread`]), which of them wait for
//! Claude, and how Claude hears of it. A comment that a person sends in the session's own page wakes
//! Claude at once ([`Posted`] and [`listen`]). One that came any other way, such as with a git pull, may
//! be anyone's words, so it waits for the person's next prompt ([`announce`]).
//!
//! What a thread is about differs from canvas to canvas, so [`Thread`] takes that as its `A`.

mod announce;
mod listen;
mod posted;
mod threads;
mod time;

pub use announce::{Unread, announce, places, plain};
pub use listen::{listen, listen_home};
pub use posted::{Posted, PostedFile, Request, Standing, Wait, posted_file};
pub use threads::*;
pub use time::{millis, time_of};
