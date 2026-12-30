//! Finding the same elements again after a file changed some other way than through an edit.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use crate::diagnostic::Diagnostics;
use crate::parse::{parse, split_bom, with_stack};
use crate::tree::{Attr, Tree};

/// Match the elements of two versions of a file, so what is anchored to an id can follow it. The
/// answer maps each old id to the new one. An element that is gone, or that could be any of
/// several, is left out.
///
/// Pinned ids match first, then elements whose source did not change, then what is left under the
/// same parent, by how much it still has in common.
pub fn follow_ids(
    file: &str,
    before: &str,
    after: &str,
) -> Result<BTreeMap<String, String>, Diagnostics> {
    with_stack(file, after, || {
        let old = Version::read(file, before)?;
        let new = Version::read(file, after)?;
        let mut matcher = Matcher {
            to: vec![None; old.tree.nodes.len()],
            taken: vec![false; new.tree.nodes.len()],
            old,
            new,
        };
        matcher.run();
        let Matcher { old, new, to, .. } = matcher;
        let pairs = to.iter().enumerate().filter_map(|(i, to)| Some((i, (*to)?)));
        Ok(pairs
            .map(|(i, j)| (old.tree.nodes[i].id.clone(), new.tree.nodes[j].id.clone()))
            .collect())
    })
}

struct Version {
    tree: Tree,
    /// Each element's source without its spacing.
    source: Vec<String>,
    /// What describes an element by itself: its text and its props.
    traits: Vec<Vec<String>>,
}

impl Version {
    fn read(file: &str, source: &str) -> Result<Self, Diagnostics> {
        let (_, text) = split_bom(source);
        let parsed = parse(file, text)?;
        let tree = Tree::new(file, text, &parsed);
        let squeeze = |range: &Range<usize>| {
            text[range.clone()].split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let describe = |(i, node): (usize, &crate::tree::Node)| {
            let attrs = node.attrs.iter().map(Attr::range).map(squeeze);
            attrs.chain(tree.texts(i).into_iter().map(|t| format!("text {t}"))).collect()
        };
        let traits = tree.nodes.iter().enumerate().map(describe).collect();
        let source = tree.nodes.iter().map(|n| squeeze(&n.range)).collect();
        Ok(Self { tree, source, traits })
    }

    /// An element and everything inside it.
    fn block(&self, node: usize) -> Range<usize> {
        let end = self.tree.nodes[node].range.end;
        let inside = self.tree.nodes[node..].iter().take_while(|n| n.range.start < end).count();
        node..node + inside
    }
}

struct Matcher {
    old: Version,
    new: Version,
    to: Vec<Option<usize>>,
    taken: Vec<bool>,
}

impl Matcher {
    fn pair(&mut self, old: usize, new: usize) {
        if self.to[old].is_none() && !self.taken[new] {
            self.to[old] = Some(new);
            self.taken[new] = true;
        }
    }

    fn run(&mut self) {
        for i in 0..self.to.len() {
            let node = &self.old.tree.nodes[i];
            if node.pinned
                && let Some(j) = self.new.tree.find(&node.id)
                && self.new.tree.nodes[j].pinned
            {
                self.pair(i, j);
            }
        }
        self.unchanged();
        // Parents come before their children, so each group is only met once its parent is settled.
        self.siblings(None);
        for i in 0..self.to.len() {
            self.siblings(Some(i));
        }
    }

    /// Pair elements that read the same and appear once in each version, with all they hold.
    fn unchanged(&mut self) {
        let once = |version: &Version| {
            let mut seen: HashMap<String, Option<usize>> = HashMap::new();
            for (i, source) in version.source.iter().enumerate() {
                seen.entry(source.clone()).and_modify(|at| *at = None).or_insert(Some(i));
            }
            seen
        };
        let (old, new) = (once(&self.old), once(&self.new));
        for i in 0..self.to.len() {
            let source = &self.old.source[i];
            if old[source] == Some(i)
                && let Some(Some(j)) = new.get(source)
            {
                for (i, j) in self.old.block(i).zip(self.new.block(*j)) {
                    self.pair(i, j);
                }
            }
        }
    }

    /// Pair what is left among the children of one matched element, or at the top of the file.
    fn siblings(&mut self, parent: Option<usize>) {
        let new_parent = match parent.map(|p| self.to[p]) {
            Some(None) => return,
            Some(Some(new)) => Some(new),
            None => None,
        };
        let left = |version: &Version, parent: Option<usize>, free: &dyn Fn(usize) -> bool| {
            let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (i, node) in version.tree.nodes.iter().enumerate() {
                if node.parent == parent && free(i) {
                    let place = if parent.is_none() { node.id.as_str() } else { "" };
                    let root = place.split('/').next().unwrap_or_default();
                    groups.entry(format!("{root}/{}", node.name)).or_default().push(i);
                }
            }
            groups
        };
        let old = left(&self.old, parent, &|i| self.to[i].is_none());
        let mut new = left(&self.new, new_parent, &|j| !self.taken[j]);
        for (name, old) in old {
            let new = new.remove(&name).unwrap_or_default();
            let mut scored: Vec<(usize, usize, usize)> = vec![];
            for i in &old {
                for j in &new {
                    let theirs = &self.new.traits[*j];
                    let mine = &self.old.traits[*i];
                    let shared = mine.iter().filter(|t| theirs.contains(t)).count();
                    if shared > 0 {
                        scored.push((shared, *i, *j));
                    }
                }
            }
            scored.sort_by_key(|(shared, i, j)| (std::cmp::Reverse(*shared), *i, *j));
            for (_, i, j) in scored {
                self.pair(i, j);
            }
            // With nothing in common, only the count can tell which is which.
            let old: Vec<usize> = old.into_iter().filter(|i| self.to[*i].is_none()).collect();
            let new: Vec<usize> = new.into_iter().filter(|j| !self.taken[*j]).collect();
            if old.len() == new.len() {
                old.into_iter().zip(new).for_each(|(i, j)| self.pair(i, j));
            }
        }
    }
}
