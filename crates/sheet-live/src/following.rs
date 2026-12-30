//! Knows which entries of a workbook's document changed since it was last asked, so that taking in a
//! change to a large workbook does not read all of it again.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use yrs::{Doc, Observable, ReadTxn, Transact, TransactionMut, Uuid, WriteTxn};

use crate::wire::{Change, Wire};

/// The keys that changed, by root map.
type Keys = BTreeMap<String, BTreeSet<Arc<str>>>;

/// What one reader of a document has not seen yet.
#[derive(Default)]
pub struct Following {
    doc: Option<Uuid>,
    /// The root maps that say what changes in them. Another writer can add one at any time.
    maps: BTreeSet<Arc<str>>,
    keys: Arc<Mutex<Keys>>,
}

impl Following {
    /// Everything that is not in the document as `known`, which is what it held the last time.
    pub fn news(&mut self, doc: &Doc, known: &Wire) -> Vec<Change> {
        let txn = doc.transact();
        if self.doc.as_ref() == Some(&doc.guid()) && self.unfollowed(&txn).is_empty() {
            return self.noted(&txn, known);
        }
        drop(txn);
        self.news_in(&mut doc.transact_mut(), known)
    }

    /// The same, at the start of a change.
    pub(crate) fn news_in(&mut self, txn: &mut TransactionMut, known: &Wire) -> Vec<Change> {
        if txn.has_changes() {
            // What changed is only said once the transaction is over.
            return Wire::changes(known, &Wire::read(txn));
        }
        if self.doc.as_ref() == Some(&txn.doc().guid()) {
            let new = self.unfollowed(txn);
            new.iter().for_each(|name| self.follow(txn, name));
            let mut out = self.noted(txn, known);
            if !new.is_empty() {
                let is_new = |name: &str| new.iter().any(|new| **new == *name);
                let known = known.0.iter().filter(|(name, _)| is_new(name));
                let known = Wire(known.map(|(name, map)| (name.clone(), map.clone())).collect());
                out.extend(Wire::changes(&known, &Wire::read_where(txn, is_new)));
            }
            return out;
        }
        *self = Self { doc: Some(txn.doc().guid()), ..Self::default() };
        for name in self.unfollowed(txn) {
            self.follow(txn, &name);
        }
        Wire::changes(known, &Wire::read(txn))
    }

    fn unfollowed<T: ReadTxn>(&self, txn: &T) -> Vec<Arc<str>> {
        let names = txn.root_refs().map(|(name, _)| name);
        names.filter(|name| !self.maps.contains(*name)).map(Arc::from).collect()
    }

    fn follow(&mut self, txn: &mut TransactionMut, name: &Arc<str>) {
        // Not kept alive by the document, which can outlive this.
        let (keys, map) = (Arc::downgrade(&self.keys), name.to_string());
        let place = Arc::as_ptr(&self.keys) as usize;
        txn.get_or_insert_map(name.clone()).observe(place, move |txn, event| {
            let Some(all) = keys.upgrade() else { return };
            let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
            all.entry(map.clone()).or_default().extend(event.keys(txn).keys().cloned());
        });
        self.maps.insert(name.clone());
    }

    /// The changes under the keys that were noted.
    fn noted<T: ReadTxn>(&self, txn: &T, known: &Wire) -> Vec<Change> {
        let keys = std::mem::take(&mut *self.keys.lock().unwrap_or_else(PoisonError::into_inner));
        let mut out = Vec::new();
        for (map, keys) in keys {
            let root = txn.get_map(map.as_str());
            for key in keys {
                let before = known.get(&map, &key);
                let after = root.as_ref().and_then(|root| Wire::entry(root, txn, &key));
                if before != after.as_ref() {
                    let (map, key) = (map.clone(), key.to_string());
                    out.push(Change { map, key, before: before.cloned(), after });
                }
            }
        }
        out
    }
}
