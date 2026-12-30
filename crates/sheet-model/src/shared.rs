//! A sorted map whose copies share what is the same in them.
//!
//! A large sheet is copied for every edit, for every try and for every save, and most of those copies
//! differ in one cell. Here a copy costs next to nothing, a change copies only the few entries around it,
//! and comparing two copies passes over all that they share. Entries that are looked for often, such as the
//! fill runs among the cells, are found without looking at the others.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;
use std::ops::{Bound, Deref, Index, RangeBounds};
use std::slice;
use std::sync::{Arc, OnceLock};

/// The most entries of one part. A change copies the part it is in.
const MOST: usize = 64;

/// A value that a [`SharedMap`] can hold.
pub trait Sought {
    /// Whether [`SharedMap::sought`] gives it.
    fn is_sought(&self) -> bool {
        false
    }
}

impl Sought for String {}

struct Part<K, V> {
    entries: Vec<(K, V)>,
    /// Whether any of them is sought, once that was asked.
    sought: OnceLock<bool>,
}

impl<K, V> Part<K, V> {
    fn new(entries: Vec<(K, V)>) -> Self {
        Self { entries, sought: OnceLock::new() }
    }
}

impl<K, V> Deref for Part<K, V> {
    type Target = [(K, V)];

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

/// The entries of a part, to change. They are copied first when another map has them too.
fn own<K: Clone, V: Clone>(part: &mut Arc<Part<K, V>>) -> &mut Vec<(K, V)> {
    if Arc::get_mut(part).is_none() {
        *part = Arc::new(Part::new(part.entries.clone()));
    }
    let part = Arc::get_mut(part).expect("nobody else has it");
    part.sought.take();
    &mut part.entries
}

/// Works as a `BTreeMap` does, apart from what the module says.
pub struct SharedMap<K, V> {
    /// In order, and none of them empty.
    parts: Vec<Arc<Part<K, V>>>,
    len: usize,
}

/// An entry that is not the same in two maps: its key, what it was and what it is.
pub type Difference<'a, K, V> = (&'a K, Option<&'a V>, Option<&'a V>);

impl<K, V> SharedMap<K, V> {
    pub const fn new() -> Self {
        Self { parts: Vec::new(), len: 0 }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter { front: [].iter(), parts: self.parts.iter(), back: [].iter() }
    }

    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &K> + Clone {
        self.iter().map(|(key, _)| key)
    }

    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> + Clone {
        self.iter().map(|(_, value)| value)
    }

    pub fn first_key_value(&self) -> Option<(&K, &V)> {
        self.iter().next()
    }

    pub fn last_key_value(&self) -> Option<(&K, &V)> {
        self.iter().next_back()
    }
}

impl<K: Ord, V> SharedMap<K, V> {
    /// The part that a key is in or would be in, and its place there. There is none after the last entry.
    fn find<Q: Ord + ?Sized>(&self, key: &Q) -> (usize, Result<usize, usize>)
    where
        K: Borrow<Q>,
    {
        let part = self.parts.partition_point(|part| part[part.len() - 1].0.borrow() < key);
        let place = self.parts.get(part).map_or(Err(0), |entries| {
            entries.binary_search_by(|(other, _)| other.borrow().cmp(key))
        });
        (part, place)
    }

    pub fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        let (part, place) = self.find(key);
        let place = place.ok()?;
        Some(&self.parts[part][place].1)
    }

    pub fn contains_key<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.find(key).1.is_ok()
    }

    /// The part and the place where a range starts, or the first after it when `after` is set.
    fn edge<Q: Ord + ?Sized>(&self, key: &Q, after: bool) -> (usize, usize)
    where
        K: Borrow<Q>,
    {
        match self.find(key) {
            (part, Ok(place)) => (part, place + usize::from(after)),
            (part, Err(place)) => (part, place),
        }
    }

    fn edges<Q: Ord + ?Sized>(&self, range: &impl RangeBounds<Q>) -> [(usize, usize); 2]
    where
        K: Borrow<Q>,
    {
        let start = match range.start_bound() {
            Bound::Unbounded => (0, 0),
            Bound::Included(key) => self.edge(key, false),
            Bound::Excluded(key) => self.edge(key, true),
        };
        let end = match range.end_bound() {
            Bound::Unbounded => (self.parts.len(), 0),
            Bound::Included(key) => self.edge(key, true),
            Bound::Excluded(key) => self.edge(key, false),
        };
        [start, end.max(start)]
    }

    pub fn range<Q: Ord + ?Sized>(&self, range: impl RangeBounds<Q>) -> Iter<'_, K, V>
    where
        K: Borrow<Q>,
    {
        let [(first, from), (last, to)] = self.edges(&range);
        let Some(part) = self.parts.get(first) else {
            return Iter { front: [].iter(), parts: [].iter(), back: [].iter() };
        };
        if first == last {
            return Iter { front: part[from..to].iter(), parts: [].iter(), back: [].iter() };
        }
        let back = self.parts.get(last).map_or(&[][..], |part| &part[..to]);
        Iter {
            front: part[from..].iter(),
            parts: self.parts[first + 1..last].iter(),
            back: back.iter(),
        }
    }
}

impl<K: Ord, V: Sought> SharedMap<K, V> {
    /// The entries of a range whose value [is sought](Sought), in order.
    pub fn sought<Q: Ord + ?Sized>(
        &self,
        range: impl RangeBounds<Q>,
    ) -> impl Iterator<Item = (&K, &V)>
    where
        K: Borrow<Q>,
    {
        let [(first, from), (last, to)] = self.edges(&range);
        let parts = self.parts.iter().enumerate().take(last + 1).skip(first);
        let some = parts.filter(|(_, part)| {
            *part.sought.get_or_init(|| part.iter().any(|(_, value)| value.is_sought()))
        });
        let entries = some.flat_map(move |(at, part)| {
            let start = if at == first { from } else { 0 };
            let end = if at == last { to } else { part.len() };
            &part[start..end]
        });
        entries.filter(|(_, value)| value.is_sought()).map(|(key, value)| (key, value))
    }
}

impl<K: Ord + Clone, V: Clone> SharedMap<K, V> {
    pub fn get_mut<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        let (part, place) = self.find(key);
        let place = place.ok()?;
        Some(&mut own(&mut self.parts[part])[place].1)
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let (at, place) = self.find(&key);
        let place = match place {
            Ok(place) => {
                let entry = &mut own(&mut self.parts[at])[place];
                return Some(std::mem::replace(&mut entry.1, value));
            }
            Err(place) => place,
        };
        self.len += 1;
        if at == self.parts.len() {
            // Read in order, every part ends up full.
            match self.parts.last_mut().filter(|last| last.len() < MOST) {
                Some(last) => own(last).push((key, value)),
                None => {
                    let mut part = Vec::with_capacity(MOST);
                    part.push((key, value));
                    self.parts.push(Arc::new(Part::new(part)));
                }
            }
            return None;
        }
        let part = own(&mut self.parts[at]);
        part.insert(place, (key, value));
        if part.len() > MOST {
            let rest = part.split_off(part.len() / 2);
            self.parts.insert(at + 1, Arc::new(Part::new(rest)));
        }
        None
    }

    pub fn remove<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        let (at, place) = self.find(key);
        let place = place.ok()?;
        self.len -= 1;
        if self.parts[at].len() == 1 {
            let part = self.parts.remove(at);
            return part.first().map(|(_, value)| value.clone());
        }
        Some(own(&mut self.parts[at]).remove(place).1)
    }

    /// Puts what `to` gives in the place of the values in a range. The others stay shared.
    pub fn update<Q: Ord + ?Sized>(
        &mut self,
        range: impl RangeBounds<Q>,
        mut to: impl FnMut(&K, &V) -> Option<V>,
    ) where
        K: Borrow<Q>,
    {
        let [(first, from), (last, end)] = self.edges(&range);
        for at in first..self.parts.len().min(last + 1) {
            let part = &mut self.parts[at];
            let start = if at == first { from } else { 0 };
            let end = if at == last { end } else { part.len() };
            let news = (start..end).filter_map(|n| Some((n, to(&part[n].0, &part[n].1)?)));
            let news: Vec<(usize, V)> = news.collect();
            if !news.is_empty() {
                let entries = own(part);
                news.into_iter().for_each(|(n, value)| entries[n].1 = value);
            }
        }
    }

    /// Every entry, with its value to change. Nothing stays shared: where few of them change, use
    /// [`update`](Self::update).
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> {
        self.parts.iter_mut().flat_map(own).map(|(key, value)| (&*key, value))
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.iter_mut().map(|(_, value)| value)
    }

    /// Keeps the entries that `keep` says. Parts that keep all of theirs stay shared.
    pub fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        self.len = 0;
        self.parts.retain_mut(|part| {
            let kept: Vec<bool> = part.iter().map(|(key, value)| keep(key, value)).collect();
            let count = kept.iter().filter(|kept| **kept).count();
            if count > 0 && count < kept.len() {
                let mut kept = kept.into_iter();
                own(part).retain(|_| kept.next().unwrap_or(true));
            }
            self.len += count;
            count > 0
        });
    }
}

impl<K: Ord, V: PartialEq> SharedMap<K, V> {
    /// What is not the same in `next`, in order. What the two share is not looked at.
    pub fn differences<'a>(&'a self, next: &'a Self) -> Vec<Difference<'a, K, V>> {
        let mut out = Vec::new();
        let (mut old, mut new) = (Walk::new(&self.parts), Walk::new(&next.parts));
        loop {
            if let (Some(a), Some(b)) = (old.whole(), new.whole())
                && Arc::ptr_eq(a, b)
            {
                old.pass();
                new.pass();
                continue;
            }
            let (was, is) = (old.entry(), new.entry());
            let order = match (was, is) {
                (None, None) => return out,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some((a, _)), Some((b, _))) => a.cmp(b),
            };
            match (order, was, is) {
                (Ordering::Less, Some((key, was)), _) => out.push((key, Some(was), None)),
                (Ordering::Greater, _, Some((key, is))) => out.push((key, None, Some(is))),
                (_, Some((_, was)), Some((key, is))) if was != is => {
                    out.push((key, Some(was), Some(is)));
                }
                _ => {}
            }
            if order.is_le() {
                old.step();
            }
            if order.is_ge() {
                new.step();
            }
        }
    }
}

/// Goes through the entries of a map, and past whole parts.
struct Walk<'a, K, V> {
    parts: &'a [Arc<Part<K, V>>],
    at: usize,
}

impl<'a, K, V> Walk<'a, K, V> {
    fn new(parts: &'a [Arc<Part<K, V>>]) -> Self {
        Self { parts, at: 0 }
    }

    /// The part that begins here, if one does.
    fn whole(&self) -> Option<&'a Arc<Part<K, V>>> {
        self.parts.first().filter(|_| self.at == 0)
    }

    fn pass(&mut self) {
        self.parts = &self.parts[1..];
        self.at = 0;
    }

    fn entry(&self) -> Option<&'a (K, V)> {
        self.parts.first().map(|part| &part[self.at])
    }

    fn step(&mut self) {
        self.at += 1;
        if self.parts.first().is_some_and(|part| part.len() == self.at) {
            self.pass();
        }
    }
}

/// The entries of a map in order, from either end.
pub struct Iter<'a, K, V> {
    front: slice::Iter<'a, (K, V)>,
    parts: slice::Iter<'a, Arc<Part<K, V>>>,
    back: slice::Iter<'a, (K, V)>,
}

impl<K, V> Clone for Iter<'_, K, V> {
    fn clone(&self) -> Self {
        Self { front: self.front.clone(), parts: self.parts.clone(), back: self.back.clone() }
    }
}

impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((key, value)) = self.front.next() {
                return Some((key, value));
            }
            match self.parts.next() {
                Some(part) => self.front = part.iter(),
                None => return self.back.next().map(|(key, value)| (key, value)),
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let ends = self.front.len() + self.back.len();
        (ends + self.parts.len(), Some(ends + self.parts.len() * (MOST + 1)))
    }
}

impl<K, V> DoubleEndedIterator for Iter<'_, K, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((key, value)) = self.back.next_back() {
                return Some((key, value));
            }
            match self.parts.next_back() {
                Some(part) => self.back = part.iter(),
                None => return self.front.next_back().map(|(key, value)| (key, value)),
            }
        }
    }
}

impl<'a, K, V> IntoIterator for &'a SharedMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// The entries of a map that is used up.
pub struct IntoIter<K, V> {
    part: std::vec::IntoIter<(K, V)>,
    rest: std::vec::IntoIter<Arc<Part<K, V>>>,
}

impl<K: Clone, V: Clone> Iterator for IntoIter<K, V> {
    type Item = (K, V);

    fn next(&mut self) -> Option<(K, V)> {
        loop {
            if let Some(entry) = self.part.next() {
                return Some(entry);
            }
            let part = Arc::try_unwrap(self.rest.next()?);
            let entries = part.map_or_else(|part| part.entries.clone(), |part| part.entries);
            self.part = entries.into_iter();
        }
    }
}

impl<K: Clone, V: Clone> IntoIterator for SharedMap<K, V> {
    type Item = (K, V);
    type IntoIter = IntoIter<K, V>;

    fn into_iter(self) -> Self::IntoIter {
        IntoIter { part: Vec::new().into_iter(), rest: self.parts.into_iter() }
    }
}

impl<K: Ord + Clone, V: Clone> Extend<(K, V)> for SharedMap<K, V> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, entries: I) {
        for (key, value) in entries {
            self.insert(key, value);
        }
    }
}

impl<K: Ord + Clone, V: Clone> FromIterator<(K, V)> for SharedMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(entries: I) -> Self {
        let mut entries: Vec<(K, V)> = entries.into_iter().collect();
        if !entries.is_sorted_by(|(a, _), (b, _)| a < b) {
            // Of one key, the last value counts.
            entries.sort_by(|(a, _), (b, _)| a.cmp(b));
            entries.dedup_by(|next, kept| {
                let same = next.0 == kept.0;
                if same {
                    std::mem::swap(next, kept);
                }
                same
            });
        }
        let len = entries.len();
        let mut entries = entries.into_iter();
        let part = |_| Arc::new(Part::new(entries.by_ref().take(MOST).collect()));
        Self { parts: (0..len.div_ceil(MOST)).map(part).collect(), len }
    }
}

impl<K: Ord + Clone, V: Clone, const N: usize> From<[(K, V); N]> for SharedMap<K, V> {
    fn from(entries: [(K, V); N]) -> Self {
        entries.into_iter().collect()
    }
}

impl<K, V> Default for SharedMap<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> Clone for SharedMap<K, V> {
    fn clone(&self) -> Self {
        Self { parts: self.parts.clone(), len: self.len }
    }
}

impl<K: PartialEq, V: PartialEq> PartialEq for SharedMap<K, V> {
    fn eq(&self, other: &Self) -> bool {
        let shared = || {
            let mut pairs = self.parts.iter().zip(&other.parts);
            self.parts.len() == other.parts.len()
                && pairs.all(|(a, b)| Arc::ptr_eq(a, b) || a[..] == b[..])
        };
        self.len == other.len && (shared() || self.iter().eq(other.iter()))
    }
}

impl<K: Eq, V: Eq> Eq for SharedMap<K, V> {}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for SharedMap<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_map().entries(self).finish()
    }
}

impl<K: Ord + Borrow<Q>, Q: Ord + ?Sized, V> Index<&Q> for SharedMap<K, V> {
    type Output = V;

    fn index(&self, key: &Q) -> &V {
        self.get(key).expect("the key is in the map")
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    impl Sought for u64 {
        fn is_sought(&self) -> bool {
            self.is_multiple_of(50)
        }
    }

    /// Numbers that are the same at each run.
    struct Chance(u64);

    impl Chance {
        fn below(&mut self, most: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % most
        }
    }

    fn sound(map: &SharedMap<u64, u64>, plain: &BTreeMap<u64, u64>) {
        assert!(map.parts.iter().all(|part| (1..=MOST).contains(&part.len())));
        assert_eq!(map.len(), plain.len());
        assert!(map.iter().eq(plain.iter()));
        assert!(map.iter().rev().eq(plain.iter().rev()));
        let sought = plain.range(100..=2000).filter(|(_, value)| value.is_sought());
        assert!(map.sought(100..=2000).eq(sought));
    }

    #[test]
    fn it_does_what_a_plain_map_does() {
        let mut chance = Chance(3);
        let (mut map, mut plain) = (SharedMap::new(), BTreeMap::new());
        for round in 0..20_000 {
            let key = chance.below(3000);
            // Grows at first and shrinks later.
            if chance.below(20_000) > round {
                assert_eq!(map.insert(key, round), plain.insert(key, round));
            } else {
                assert_eq!(map.remove(&key), plain.remove(&key));
            }
            let key = chance.below(3000);
            assert_eq!(map.get(&key), plain.get(&key));
            assert_eq!(map.contains_key(&key), plain.contains_key(&key));
            if let Some(value) = map.get_mut(&key) {
                *value += 1;
                *plain.get_mut(&key).unwrap() += 1;
            }
            if round % 500 == 0 {
                sound(&map, &plain);
            }
        }
        for _ in 0..500 {
            let (a, b) = (chance.below(3000), chance.below(3000));
            let (a, b) = (a.min(b), a.max(b));
            assert!(map.range(a..=b).eq(plain.range(a..=b)));
            assert!(map.range(a..b).rev().eq(plain.range(a..b).rev()));
            assert!(map.range(a..).eq(plain.range(a..)));
            assert!(map.range(..b).eq(plain.range(..b)));
        }
        map.update(200..=1700, |key, value| (key % 5 == 0).then_some(value + 1));
        plain
            .range_mut(200..=1700)
            .filter(|(key, _)| *key % 5 == 0)
            .for_each(|(_, value)| *value += 1);
        sound(&map, &plain);
        map.retain(|key, _| key % 3 == 0);
        plain.retain(|key, _| key % 3 == 0);
        sound(&map, &plain);
        assert!(map.clone().into_iter().eq(plain));
    }

    #[test]
    fn a_range_between_two_parts_ends_where_it_should() {
        let map: SharedMap<u64, u64> = (0..300).map(|n| (n * 2, n)).collect();
        let plain: BTreeMap<u64, u64> = (0..300).map(|n| (n * 2, n)).collect();
        for a in 0..600 {
            for b in [a, a + 1, a + 2, a + 127, a + 128, a + 129, 700] {
                assert!(map.range(a..=b).eq(plain.range(a..=b)), "{a} to {b}");
                assert!(map.range(a..=b).rev().eq(plain.range(a..=b).rev()), "{a} to {b}");
            }
        }
        assert_eq!(map.range(700..).next(), None);
        assert_eq!(SharedMap::<u64, u64>::new().range(..).next(), None);
    }

    #[test]
    fn copies_share_all_but_what_changed() {
        let old: SharedMap<u64, u64> = (0..10_000).map(|n| (n * 2, n)).collect();
        let mut new = old.clone();
        let shared = |new: &SharedMap<u64, u64>| {
            let same = |part: &&Arc<_>| old.parts.iter().any(|other| Arc::ptr_eq(part, other));
            new.parts.iter().filter(same).count()
        };
        assert_eq!(old, new);
        assert!(old.differences(&new).is_empty());
        new.insert(5001, 1);
        new.remove(&40);
        *new.get_mut(&9000).unwrap() = 7;
        new.retain(|key, _| *key != 12_000);
        assert_eq!(shared(&new), old.parts.len() - 4);
        assert_ne!(old, new);
        let differences = old.differences(&new);
        let expected = [
            (&40, Some(&20), None),
            (&5001, None, Some(&1)),
            (&9000, Some(&4500), Some(&7)),
            (&12_000, Some(&6000), None),
        ];
        assert_eq!(differences, expected);
        assert_eq!(old.len(), 10_000);
    }

    #[test]
    fn it_is_made_from_entries_in_any_order() {
        let mut chance = Chance(5);
        let entries: Vec<(u64, u64)> =
            (0..5000).map(|_| (chance.below(3000), chance.below(100))).collect();
        let plain: BTreeMap<u64, u64> = entries.iter().copied().collect();
        sound(&entries.into_iter().collect(), &plain);
    }

    #[test]
    fn differences_are_those_of_plain_maps() {
        let mut chance = Chance(11);
        for _ in 0..200 {
            let entry = |chance: &mut Chance| (chance.below(400), chance.below(3));
            let old: SharedMap<u64, u64> = (0..300).map(|_| entry(&mut chance)).collect();
            let mut new = old.clone();
            for _ in 0..chance.below(60) {
                let (key, value) = entry(&mut chance);
                if value == 0 {
                    new.remove(&key)
                } else {
                    new.insert(key, value)
                };
            }
            let keys: std::collections::BTreeSet<u64> =
                old.keys().chain(new.keys()).copied().collect();
            let plain: Vec<_> = keys
                .iter()
                .filter(|key| old.get(*key) != new.get(*key))
                .map(|key| (key, old.get(key), new.get(key)))
                .collect();
            assert_eq!(old.differences(&new), plain);
            assert_eq!(old == new, plain.is_empty());
        }
    }
}
