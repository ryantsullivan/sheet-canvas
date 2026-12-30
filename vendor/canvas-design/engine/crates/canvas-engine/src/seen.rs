//! Waiting for the last edits of a page, so that a file made from the engine's copy of a document is
//! what the person sees.

use std::time::Duration;

use yrs::updates::decoder::Decode;
use yrs::{ReadTxn, Snapshot, Transact};

use crate::{LiveDoc, ToolError};

/// How often, and how far apart, the engine looks.
const LOOKS: usize = 100;
const APART: Duration = Duration::from_millis(30);

impl LiveDoc {
    /// Waits until the edits that a page has made are here, for up to three seconds. `seen` is the
    /// page's `Y.encodeSnapshot(Y.snapshot(doc))`, which it sends with what it asks for. A state vector
    /// is not enough, as it does not change when something is only taken away.
    pub async fn arrive(&self, seen: &[u8]) -> Result<(), ToolError> {
        let seen = Snapshot::decode_v1(seen)
            .map_err(|_| ToolError::new("`seen` is not a snapshot of a document."))?;
        for look in 0..LOOKS {
            if look > 0 {
                tokio::time::sleep(APART).await;
            }
            if has(&self.doc().transact().snapshot(), &seen) {
                return Ok(());
            }
        }
        Err(ToolError::new(
            "The last changes on this page are not saved yet. Try again when it says Saved.",
        ))
    }
}

/// Whether a document has all that another one has had added and taken away.
fn has(here: &Snapshot, seen: &Snapshot) -> bool {
    let added = seen.state_map.iter().all(|(who, clock)| here.state_map.get(who) >= *clock);
    added
        && seen.delete_set.iter().all(|(who, gone)| {
            let mut own: Vec<_> = here
                .delete_set
                .get(who)
                .into_iter()
                .flat_map(|r| r.iter().map(|(range, ())| range.clone()))
                .collect();
            own.sort_by_key(|range| range.start);
            gone.iter().all(|range| {
                let reached = own.iter().fold(range.start, |at, own| match own.contains(&at) {
                    true => own.end,
                    false => at,
                });
                reached >= range.end
            })
        })
}

#[cfg(test)]
mod tests {
    use yrs::updates::encoder::Encode;
    use yrs::{Doc, Map, Update};

    use super::*;

    #[test]
    fn what_was_only_taken_away_counts_too() {
        let (page, engine) = (Doc::new(), Doc::new());
        let copy = |from: &Doc, to: &Doc| {
            let all = from.transact().encode_state_as_update_v1(&Default::default());
            to.transact_mut().apply_update(Update::decode_v1(&all).unwrap()).unwrap();
        };
        let seen = |doc: &Doc| Snapshot::decode_v1(&doc.transact().snapshot().encode_v1()).unwrap();
        let words = page.get_or_insert_map("words");
        for word in ["a", "b", "c"] {
            words.insert(&mut page.transact_mut(), word, 1);
        }
        assert!(!has(&seen(&engine), &seen(&page)));
        copy(&page, &engine);
        assert!(has(&seen(&engine), &seen(&page)));
        for word in ["a", "c", "b"] {
            words.remove(&mut page.transact_mut(), word);
            assert!(!has(&seen(&engine), &seen(&page)), "{word}");
            assert!(has(&seen(&page), &seen(&engine)));
            copy(&page, &engine);
            assert!(has(&seen(&engine), &seen(&page)), "{word}");
        }
    }
}
