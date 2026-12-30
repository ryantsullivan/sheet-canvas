//! The JSX elements of a file: their ids, and what the source says about each of them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use swc_common::{Span, Spanned};
use swc_ecma_ast::*;
use swc_ecma_visit::{Visit, VisitWith};

use crate::data::{Datum, Kind, Names, Rows, Source, sample_sets};
use crate::diagnostic::{Diagnostic, Diagnostics, Severity, position};
use crate::parse::{Parsed, parse, split_bom, with_stack};
use crate::read::bound_counts;

/// The attribute that ties an element on the page to its JSX.
pub const ID_ATTR: &str = "data-dc-id";

/// One JSX element of a file, as a layers or properties panel shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Element {
    pub id: String,
    /// The tag as written, such as `div`, `Button` or `Card.Header`.
    pub name: String,
    /// The id of the element around it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The component whose code it is in, when that is not the default export.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    pub line: usize,
    pub column: usize,
    /// True when the id is written in the source, so it outlives any change around the element.
    pub pinned: bool,
    /// True when the element is drawn in a loop, so an edit changes every copy.
    pub repeated: bool,
    /// True when it sits straight inside another element, so an edit can move it. False inside a
    /// condition, a loop or a prop, and at the top of a component.
    pub direct: bool,
    /// True when its only child is text, so the words can be retyped in place.
    pub text: bool,
    /// The pieces of text written directly inside it, in order. An edit names one by its index.
    pub texts: Vec<String>,
    /// All its words as they are read, when some of them stand in elements inside the line, such
    /// as one bold word or a link. `texts` leaves those out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<String>,
    /// Its words with the elements in the line that hold some of them, such as one bold word. One list for
    /// each stretch that nothing else parts. Left out when each of `texts` stands alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<Vec<Said>>,
    pub props: BTreeMap<String, Setting>,
    /// The properties of an inline `style={{ … }}`.
    pub style: BTreeMap<String, Setting>,
    /// True when it also takes props from a spread (`{...props}`), which are not listed.
    pub spread: bool,
    /// What its props and children take from data that is written elsewhere in the file, or in a way
    /// that only code can.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<Datum>,
    /// For what a loop draws once for each item of a list in the file: how many there are, so that
    /// [`crate::Edit::CopyItems`] and [`crate::Edit::RemoveItems`] can change that. More than one when the
    /// list comes with the sample data.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Items>,
}

/// The items of a list that a loop goes through.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Items {
    /// The set of sample data that the list is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<String>,
    pub count: usize,
}

/// Words as they stand in the source: written there, or in an element that holds nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Said {
    Words(String),
    Piece { id: String, words: Vec<Said> },
}

/// What the source gives a prop or a style property.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Setting {
    /// A plain value, which a direct edit can replace.
    Value(Value),
    /// An expression, as written. Changing it means changing code.
    Code(String),
}

/// List the elements of a file without compiling it.
pub fn outline(file: &str, source: &str) -> Result<Vec<Element>, Diagnostics> {
    with_stack(file, source, || {
        let (_, text) = split_bom(source);
        let parsed = parse(file, text)?;
        Ok(Tree::new(file, text, &parsed).elements(text))
    })
}

pub(crate) struct Tree {
    /// In source order, so an element's descendants follow it directly.
    pub nodes: Vec<Node>,
    /// Everything that holds JSX children, in source order: elements and fragments.
    pub containers: Vec<Container>,
    /// Template literals and other text whose line breaks are part of a value.
    pub verbatim: Vec<Range<usize>>,
    pub warnings: Vec<Diagnostic>,
    /// Names declared or imported at the top of the file.
    pub declared: HashSet<String>,
    /// How many times each name is bound anywhere in the file.
    pub bound: BTreeMap<String, usize>,
    /// The default export, when it is a plain function.
    pub component: Option<Component>,
    /// The object of `export const tweaks = { … }`.
    pub tweaks: Option<Object>,
    /// Where a new statement can go: after the imports, or `'use client'` and the like, which only
    /// count at the top.
    pub after_imports: usize,
}

pub(crate) struct Component {
    pub range: Range<usize>,
    pub props: Props,
}

/// How a component takes its props.
pub(crate) enum Props {
    /// Not at all: `()`. The offset is right after the bracket opens.
    None(usize),
    /// `({ gap = 24, ...rest })`. The offset is right after the brace opens.
    Named(usize, Vec<TakenProp>),
    /// Any other way, such as `(props)`.
    Whole,
}

pub(crate) struct TakenProp {
    /// None for the rest.
    pub name: Option<String>,
    pub range: Range<usize>,
    /// True when the code calls it by its own name, and not `{ gap: space }`.
    pub plain: bool,
    pub default: Option<Setting>,
}

pub(crate) struct Node {
    pub id: String,
    pub pinned: bool,
    pub name: String,
    pub range: Range<usize>,
    /// From `<` to the end of the name and its type arguments.
    pub head_end: usize,
    pub opening_end: usize,
    pub closing_start: Option<usize>,
    pub attrs: Vec<Attr>,
    pub parent: Option<usize>,
    /// The index of its own children in [`Tree::containers`].
    pub container: usize,
    /// The nearest child position around it.
    pub slot: Option<Slot>,
    pub repeated: bool,
    /// Where the data is written that its props and children show.
    pub data: Vec<Source>,
    /// For what a loop draws once for each item: the items, for each set of sample data they are in.
    pub rows: Vec<(Option<String>, Rows)>,
    /// What the loop calls an item.
    pub item: ItemName,
    root: String,
}

/// How the function of a loop takes an item.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum ItemName {
    /// `(row) =>`
    Whole(String),
    /// `({ name, owner }) =>`, with the place right after the brace.
    Fields(usize),
    #[default]
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Slot {
    pub container: usize,
    pub unit: usize,
    /// The element itself is the child, rather than sitting inside an expression that is.
    pub direct: bool,
}

pub(crate) struct Container {
    pub start: usize,
    pub units: Vec<Unit>,
    /// The function or block it is in. Names visible in one may not be visible in another.
    pub scope: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Unit {
    pub range: Range<usize>,
    pub kind: UnitKind,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum UnitKind {
    /// Whitespace that JSX drops, or a comment.
    Nothing,
    Comment,
    /// JSX text, as the page shows it.
    Text(String),
    /// A string in braces: `{"text"}`.
    Quoted(String),
    Element(usize),
    /// A function given to the element as its only child, which any other child would break.
    Render,
    Code,
}

impl Unit {
    /// Whether it puts anything on the page.
    pub fn shows(&self) -> bool {
        !matches!(self.kind, UnitKind::Nothing | UnitKind::Comment)
    }

    pub fn text(&self) -> Option<&str> {
        match &self.kind {
            UnitKind::Text(t) | UnitKind::Quoted(t) => Some(t),
            _ => None,
        }
    }
}

pub(crate) enum Attr {
    Named { name: String, range: Range<usize>, value: AttrValue },
    Spread { range: Range<usize> },
}

pub(crate) struct AttrValue {
    pub setting: Setting,
    /// The object of a `style={{ … }}`.
    pub object: Option<Object>,
}

pub(crate) struct Object {
    pub range: Range<usize>,
    pub entries: Vec<Entry>,
}

pub(crate) struct Entry {
    /// None for a spread, a computed key or a method, which could set anything.
    pub name: Option<String>,
    pub range: Range<usize>,
    pub value_range: Range<usize>,
    pub setting: Setting,
}

impl Attr {
    pub fn range(&self) -> &Range<usize> {
        match self {
            Self::Named { range, .. } | Self::Spread { range } => range,
        }
    }
}

impl Tree {
    pub fn new(file: &str, text: &str, parsed: &Parsed) -> Self {
        let mut walk = Self::walk(text, parsed, None);
        let mut of_sets: Vec<Vec<Source>> = vec![vec![]; walk.tree.nodes.len()];
        let mut rows = vec![(vec![], ItemName::None); walk.tree.nodes.len()];
        for sample in sample_sets(&parsed.module) {
            let with = Self::walk(text, parsed, Some(&sample)).tree;
            for ((all, (rows, item)), with) in of_sets.iter_mut().zip(&mut rows).zip(with.nodes) {
                let sample = Some(sample.clone());
                rows.extend(with.rows.into_iter().map(|(_, all)| (sample.clone(), all)));
                if with.item != ItemName::None {
                    *item = with.item;
                }
                all.extend(with.data.into_iter().map(|s| Source { sample: sample.clone(), ..s }));
            }
        }
        for (node, (rows, item)) in walk.tree.nodes.iter_mut().zip(rows) {
            // What no set changes is told once.
            if !rows.is_empty() && node.rows.iter().all(|(_, rows)| rows.all.is_empty()) {
                (node.rows, node.item) = (rows, item);
            }
        }
        for (node, of_sets) in walk.tree.nodes.iter_mut().zip(of_sets) {
            let same = |a: &Source, b: &Source| (&a.prop, a.part) == (&b.prop, b.part);
            let fills = |s: &Source, d: &Source| {
                d.written.iter().zip(&s.written).any(|(d, s)| d.is_none() && s.is_some())
            };
            // What no set changes is told once. Where a set knows more, such as one of several copies, each
            // set tells all of it.
            node.data.retain(|d| !of_sets.iter().any(|s| same(s, d) && fills(s, d)));
            let known = node.data.clone();
            node.data.extend(of_sets.into_iter().filter(|s| !known.iter().any(|d| same(s, d))));
        }
        walk.tree.component = walk.component();
        walk.tree.tweaks = tweaks_declaration(&parsed.module)
            .and_then(|d| object_of(d.init.as_deref()?))
            .map(|o| walk.object(o));
        let last = parsed.module.body.iter().rev().find_map(|item| match item {
            ModuleItem::ModuleDecl(ModuleDecl::Import(import)) => Some(import.span),
            _ => None,
        });
        let last = last.or_else(|| {
            let directive = |item: &&ModuleItem| {
                matches!(item, ModuleItem::Stmt(Stmt::Expr(e)) if matches!(&*e.expr, Expr::Lit(Lit::Str(_))))
            };
            parsed.module.body.iter().take_while(directive).last().map(Spanned::span)
        });
        let shebang =
            parsed.module.shebang.as_ref().map_or(0, |_| {
                text.find('\n').map_or(text.len(), |end| text[..end].trim_end().len())
            });
        walk.tree.after_imports = last.map_or(shebang, |span| parsed.range(span).end);
        let mut tree = walk.tree;
        tree.assign_ids(file, text);
        tree
    }

    /// Read every element, with the data that they get of one set of `samples` when `sample` names it.
    fn walk<'a>(text: &'a str, parsed: &'a Parsed, sample: Option<&str>) -> Walk<'a> {
        let bound = bound_counts(&parsed.module);
        let count = |name: &str| bound.get(name).copied().unwrap_or(0);
        let names = Names::new(&parsed.module, count, sample);
        let mut walk = Walk {
            names,
            entering: false,
            drawn: None,
            text,
            parsed,
            fragments: fragment_names(&parsed.module),
            tree: Tree {
                nodes: vec![],
                containers: vec![],
                verbatim: vec![],
                warnings: vec![],
                declared: declared_names(&parsed.module),
                bound,
                component: None,
                tweaks: None,
                after_imports: 0,
            },
            root: None,
            parent: None,
            slot: None,
            scopes: vec![0],
            next_scope: 1,
            repeated: false,
        };
        parsed.module.visit_with(&mut walk);
        walk
    }

    /// A pinned id wins. Any other id is a path: the component, then each tag down to the element,
    /// numbered among the same tags in the same parent (`Inbox/Stack/Button:2`).
    fn assign_ids(&mut self, file: &str, text: &str) {
        let mut used = HashSet::new();
        for node in &mut self.nodes {
            let written = node.attrs.iter().rev().find_map(|a| match a {
                Attr::Named { name, range, value } if name == ID_ATTR => Some((range, value)),
                _ => None,
            });
            let Some((range, value)) = written else { continue };
            let problem = match &value.setting {
                Setting::Value(Value::String(id)) if !id.is_empty() => {
                    if used.insert(id.clone()) {
                        node.id = id.clone();
                        node.pinned = true;
                        continue;
                    }
                    format!(
                        "Another element already has the {ID_ATTR} \"{id}\", so this one gets a new id. Give each element its own."
                    )
                }
                _ => format!("{ID_ATTR} has to be a plain string, so this element gets a new id."),
            };
            self.warnings.push(Diagnostic::new(
                Severity::Warning,
                file,
                text,
                range.clone(),
                problem,
            ));
        }
        let mut counts: HashMap<String, usize> = HashMap::new();
        for i in 0..self.nodes.len() {
            let node = &self.nodes[i];
            let prefix = node.parent.map_or(&node.root, |p| &self.nodes[p].id);
            let base = format!("{prefix}/{}", node.name);
            let count = counts.entry(base.clone()).or_default();
            *count += 1;
            if node.pinned {
                continue;
            }
            let mut id = if *count == 1 { base.clone() } else { format!("{base}:{count}") };
            while used.contains(&id) {
                *count += 1;
                id = format!("{base}:{count}");
            }
            used.insert(id.clone());
            self.nodes[i].id = id;
        }
    }

    pub fn find(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.id == id)
    }

    pub fn texts(&self, node: usize) -> Vec<String> {
        self.containers[self.nodes[node].container]
            .units
            .iter()
            .filter_map(|u| u.text().map(str::to_string))
            .collect()
    }

    /// See [`Element::whole`].
    fn whole(&self, node: usize) -> Option<String> {
        let units = &self.containers[self.nodes[node].container].units;
        let inside = |u: &Unit| matches!(u.kind, UnitKind::Element(e) if self.in_line(e));
        if !units.iter().any(|u| u.text().is_some()) || !units.iter().any(inside) {
            return None;
        }
        let mut words = String::new();
        self.read_into(node, &mut words);
        Some(words)
    }

    fn read_into(&self, node: usize, words: &mut String) {
        for unit in &self.containers[self.nodes[node].container].units {
            match &unit.kind {
                UnitKind::Text(t) | UnitKind::Quoted(t) => words.push_str(t),
                UnitKind::Element(e) if self.nodes[*e].name == "br" => words.push(' '),
                UnitKind::Element(e) if self.in_line(*e) => self.read_into(*e, words),
                _ => {}
            }
        }
    }

    /// The children that belong to one line of words, by their index: see [`Element::lines`].
    pub fn stretches(&self, container: usize) -> Vec<Vec<usize>> {
        let units = &self.containers[container].units;
        let mut all: Vec<Vec<usize>> = vec![];
        let mut open = false;
        for (at, unit) in units.iter().enumerate() {
            match &unit.kind {
                UnitKind::Nothing => continue,
                kind if self.said(kind).is_some() => {
                    if !open {
                        all.push(vec![]);
                    }
                    all.last_mut().expect("one is open").push(at);
                    open = true;
                }
                _ => open = false,
            }
        }
        all
    }

    /// Nothing for an element that shows more than words, or none.
    fn said(&self, kind: &UnitKind) -> Option<Said> {
        match kind {
            UnitKind::Text(t) | UnitKind::Quoted(t) => Some(Said::Words(t.clone())),
            UnitKind::Element(e) if self.in_line(*e) => {
                let node = &self.nodes[*e];
                let inner = node.attrs.iter().any(|a| match a {
                    Attr::Named { name, .. } => {
                        name == "children" || name == "dangerouslySetInnerHTML"
                    }
                    Attr::Spread { .. } => true,
                });
                let units = self.containers[node.container].units.iter();
                let units = units.filter(|u| u.kind != UnitKind::Nothing);
                let words: Option<Vec<Said>> = units.map(|u| self.said(&u.kind)).collect();
                let words = words.filter(|words| !words.is_empty() && !inner)?;
                Some(Said::Piece { id: node.id.clone(), words })
            }
            _ => None,
        }
    }

    fn lines(&self, node: usize) -> Vec<Vec<Said>> {
        let container = self.nodes[node].container;
        let units = &self.containers[container].units;
        let stretches = self.stretches(container);
        let alone = |s: &Vec<usize>| s.len() == 1 && units[s[0]].text().is_some();
        if stretches.iter().all(alone) {
            return vec![];
        }
        let said = |at: usize| self.said(&units[at].kind).expect("it is in a stretch");
        stretches.into_iter().map(|s| s.into_iter().map(said).collect()).collect()
    }

    /// All the words in an element, with those of the elements in its line.
    pub fn read(&self, node: usize) -> String {
        let mut words = String::new();
        self.read_into(node, &mut words);
        words
    }

    /// Whether an element is part of a line of words.
    pub fn in_line(&self, node: usize) -> bool {
        // A kit's own component for a link stands among words as the plain one does.
        const INLINE: [&str; 15] = [
            "a", "Link", "span", "b", "strong", "i", "em", "u", "s", "small", "mark", "sub", "sup",
            "code", "kbd",
        ];
        INLINE.contains(&self.nodes[node].name.as_str())
    }

    fn only_text(&self, node: usize) -> bool {
        let mut shown =
            self.containers[self.nodes[node].container].units.iter().filter(|u| u.shows());
        shown.next().is_some_and(|u| u.text().is_some()) && shown.next().is_none()
    }

    pub fn elements(&self, text: &str) -> Vec<Element> {
        let element = |(i, node): (usize, &Node)| {
            let (line, column) = position(text, node.range.start);
            let mut props = BTreeMap::new();
            let mut style = BTreeMap::new();
            let mut spread = false;
            for attr in &node.attrs {
                match attr {
                    Attr::Spread { .. } => spread = true,
                    Attr::Named { name, .. } if name == ID_ATTR => {}
                    Attr::Named { name, value: AttrValue { object: Some(object), .. }, .. }
                        if name == "style" =>
                    {
                        style = object
                            .entries
                            .iter()
                            .filter_map(|e| Some((e.name.clone()?, e.setting.clone())))
                            .collect();
                    }
                    Attr::Named { name, value, .. } => {
                        props.insert(name.clone(), value.setting.clone());
                    }
                }
            }
            Element {
                id: node.id.clone(),
                name: node.name.clone(),
                parent: node.parent.map(|p| self.nodes[p].id.clone()),
                component: self
                    .component
                    .as_ref()
                    .filter(|main| !main.range.contains(&node.range.start))
                    .map(|_| node.root.clone()),
                line,
                column,
                pinned: node.pinned,
                repeated: node.repeated,
                direct: node.slot.is_some_and(|s| s.direct),
                text: self.only_text(i),
                texts: self.texts(i),
                whole: self.whole(i),
                lines: self.lines(i),
                props,
                style,
                spread,
                data: node.shown_data(),
                items: node
                    .rows
                    .iter()
                    .map(|(sample, rows)| Items { sample: sample.clone(), count: rows.all.len() })
                    .collect(),
            }
        };
        self.nodes.iter().enumerate().map(element).collect()
    }
}

/// React's own fragment, by every name this file can use for it. It takes no props but `key`, so it
/// gets no id.
fn fragment_names(module: &Module) -> HashSet<String> {
    let mut names = HashSet::from(["React.Fragment".to_string()]);
    for item in &module.body {
        let ModuleItem::ModuleDecl(ModuleDecl::Import(import)) = item else { continue };
        if import.src.value.to_string_lossy() != "react" {
            continue;
        }
        for specifier in &import.specifiers {
            let local = &specifier.local().sym;
            match specifier {
                ImportSpecifier::Named(named) => {
                    let imported = match &named.imported {
                        Some(ModuleExportName::Ident(i)) => i.sym.to_string(),
                        Some(ModuleExportName::Str(s)) => s.value.to_string_lossy().into_owned(),
                        None => local.to_string(),
                    };
                    if imported == "Fragment" {
                        names.insert(local.to_string());
                    }
                }
                _ => {
                    names.insert(format!("{local}.Fragment"));
                }
            }
        }
    }
    names
}

pub(crate) fn declared_names(module: &Module) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut declare = |decl: &Decl| match decl {
        Decl::Fn(f) => drop(names.insert(f.ident.sym.to_string())),
        Decl::Class(c) => drop(names.insert(c.ident.sym.to_string())),
        Decl::Var(var) => names.extend(bound_names(var)),
        _ => {}
    };
    let mut others = vec![];
    for item in &module.body {
        match item {
            ModuleItem::Stmt(Stmt::Decl(decl)) => declare(decl),
            ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(export)) => declare(&export.decl),
            ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultDecl(export)) => match &export.decl {
                DefaultDecl::Fn(f) => others.extend(f.ident.as_ref().map(|i| i.sym.to_string())),
                DefaultDecl::Class(c) => others.extend(c.ident.as_ref().map(|i| i.sym.to_string())),
                DefaultDecl::TsInterfaceDecl(_) => {}
            },
            ModuleItem::ModuleDecl(ModuleDecl::Import(import)) if !import.type_only => {
                others.extend(import.specifiers.iter().map(|s| s.local().sym.to_string()));
            }
            _ => {}
        }
    }
    names.extend(others);
    names
}

/// The types that are declared at the top, which are no names once the code runs.
pub(crate) fn type_names(module: &Module) -> Vec<String> {
    let name = |item: &ModuleItem| match item {
        ModuleItem::Stmt(Stmt::Decl(Decl::TsInterface(i))) => Some(i.id.sym.to_string()),
        ModuleItem::Stmt(Stmt::Decl(Decl::TsTypeAlias(t))) => Some(t.id.sym.to_string()),
        _ => None,
    };
    module.body.iter().filter_map(name).collect()
}

/// The names a declaration binds, patterns included.
pub(crate) fn bound_names(var: &VarDecl) -> Vec<String> {
    struct Names(Vec<String>);
    impl Visit for Names {
        fn visit_binding_ident(&mut self, ident: &BindingIdent) {
            self.0.push(ident.id.sym.to_string());
        }
        fn visit_expr(&mut self, _: &Expr) {}
    }
    let mut names = Names(vec![]);
    var.decls.iter().for_each(|d| d.name.visit_with(&mut names));
    names.0
}

fn element_name(name: &JSXElementName) -> String {
    fn object(obj: &JSXObject) -> String {
        match obj {
            JSXObject::Ident(i) => i.sym.to_string(),
            JSXObject::JSXMemberExpr(m) => format!("{}.{}", object(&m.obj), m.prop.sym),
        }
    }
    match name {
        JSXElementName::Ident(i) => i.sym.to_string(),
        JSXElementName::JSXMemberExpr(m) => format!("{}.{}", object(&m.obj), m.prop.sym),
        JSXElementName::JSXNamespacedName(n) => format!("{}:{}", n.ns.sym, n.name.sym),
    }
}

/// The text a page shows for JSX text: lines are trimmed where they break, and joined by a space.
pub(crate) fn shown_text(value: &str) -> String {
    let value = value.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = value.split('\n').collect();
    let last = lines.len() - 1;
    let blank = [' ', '\t'];
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let line = if i > 0 { line.trim_start_matches(blank) } else { line };
            if i < last { line.trim_end_matches(blank) } else { line }
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The value of an expression that is only data, or None when it is code.
pub(crate) fn literal(expr: &Expr) -> Option<Value> {
    Some(match expr {
        Expr::Lit(Lit::Str(s)) => Value::String(s.value.as_str()?.to_string()),
        Expr::Lit(Lit::Bool(b)) => Value::Bool(b.value),
        Expr::Lit(Lit::Null(_)) => Value::Null,
        Expr::Lit(Lit::Num(n)) => number(n.value)?,
        Expr::Unary(UnaryExpr { op: UnaryOp::Minus, arg, .. }) => match &**arg {
            Expr::Lit(Lit::Num(n)) => number(-n.value)?,
            _ => return None,
        },
        Expr::Tpl(tpl) if tpl.exprs.is_empty() => {
            Value::String(tpl.quasis.first()?.cooked.as_ref()?.as_str()?.to_string())
        }
        Expr::Paren(p) => literal(&p.expr)?,
        Expr::TsConstAssertion(e) => literal(&e.expr)?,
        Expr::Array(array) => Value::Array(
            array
                .elems
                .iter()
                .map(|e| e.as_ref().filter(|e| e.spread.is_none()).and_then(|e| literal(&e.expr)))
                .collect::<Option<_>>()?,
        ),
        Expr::Object(object) => Value::Object(
            object
                .props
                .iter()
                .map(|p| match p {
                    PropOrSpread::Prop(p) => match &**p {
                        Prop::KeyValue(kv) => Some((key_name(&kv.key)?, literal(&kv.value)?)),
                        _ => None,
                    },
                    PropOrSpread::Spread(_) => None,
                })
                .collect::<Option<_>>()?,
        ),
        _ => return None,
    })
}

/// A JSON number, whole when it is whole, so `12` does not become `12.0`.
pub(crate) fn number(n: f64) -> Option<Value> {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        return Some(Value::from(n as i64));
    }
    serde_json::Number::from_f64(n).map(Value::Number)
}

pub(crate) fn key_name(key: &PropName) -> Option<String> {
    match key {
        PropName::Ident(i) => Some(i.sym.to_string()),
        PropName::Str(s) => Some(s.value.as_str()?.to_string()),
        // `["--gap" as string]: 4` is how TypeScript lets a style set a custom property.
        PropName::Computed(c) => match uncast(&c.expr) {
            Expr::Lit(Lit::Str(s)) => Some(s.value.as_str()?.to_string()),
            _ => None,
        },
        _ => None,
    }
}

/// The object inside `{ … }`, `({ … })` or `{ … } as CSSProperties`.
pub(crate) fn object_of(expr: &Expr) -> Option<&ObjectLit> {
    match uncast(expr) {
        Expr::Object(object) => Some(object),
        _ => None,
    }
}

pub(crate) fn uncast(expr: &Expr) -> &Expr {
    match expr {
        Expr::Paren(e) => uncast(&e.expr),
        Expr::TsAs(e) => uncast(&e.expr),
        Expr::TsConstAssertion(e) => uncast(&e.expr),
        Expr::TsSatisfies(e) => uncast(&e.expr),
        expr => expr,
    }
}

/// The variable of `export const tweaks = …`.
pub(crate) fn tweaks_declaration(module: &Module) -> Option<&VarDeclarator> {
    module.body.iter().find_map(|item| match item {
        ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(ExportDecl {
            decl: Decl::Var(var), ..
        })) => var
            .decls
            .iter()
            .find(|d| matches!(&d.name, Pat::Ident(name) if &*name.id.sym == "tweaks")),
        _ => None,
    })
}

/// A function as written: all of it, and its parameters.
type Written<'a> = (Span, Vec<&'a Pat>, Span);

fn function_of(expr: &Expr) -> Option<Written<'_>> {
    match uncast(expr) {
        Expr::Arrow(f) => {
            let before = f.type_params.as_ref().map_or(f.span.shrink_to_lo(), |t| t.span);
            Some((f.span, f.params.iter().collect(), before))
        }
        Expr::Fn(f) => Some(declared_function(f.ident.as_ref(), &f.function)),
        _ => None,
    }
}

/// The one element that a function draws whenever it is called, and what it calls what it is given first.
fn drawn_by(function: &Expr) -> Option<(Span, Option<&Pat>)> {
    let element = |expr: &Expr| match uncast(expr) {
        Expr::JSXElement(element) => Some(element.span),
        _ => None,
    };
    let last = |stmts: &[Stmt]| match stmts.split_last()? {
        (Stmt::Return(last), before) if before.iter().all(|s| matches!(s, Stmt::Decl(_))) => {
            element(last.arg.as_deref()?)
        }
        _ => None,
    };
    match function {
        Expr::Arrow(f) => {
            let span = match &*f.body {
                ArrowFunctionBody::Expr(expr) => element(expr)?,
                ArrowFunctionBody::FunctionBody(block) => last(&block.stmts)?,
            };
            Some((span, f.params.first()))
        }
        Expr::Fn(f) => {
            let span = last(&f.function.body.as_ref()?.stmts)?;
            Some((span, f.function.params.first().map(|p| &p.pat)))
        }
        _ => None,
    }
}

/// The last span is what comes before the bracket of the parameters.
fn declared_function<'a>(name: Option<&Ident>, f: &'a Function) -> Written<'a> {
    let name = name.map_or(f.span.shrink_to_lo(), |i| i.span);
    let before = f.type_params.as_ref().map_or(name, |t| t.span);
    (f.span, f.params.iter().map(|p| &p.pat).collect(), before)
}

/// The function that the file exports by default: where it is, what it takes, and what comes before that.
pub(crate) fn default_function(module: &Module) -> Option<Written<'_>> {
    let named = |name: &str| {
        module.body.iter().find_map(|item| {
            let decl = match item {
                ModuleItem::Stmt(Stmt::Decl(decl)) => decl,
                ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(export)) => &export.decl,
                _ => return None,
            };
            match decl {
                Decl::Fn(f) if &*f.ident.sym == name => {
                    Some(declared_function(Some(&f.ident), &f.function))
                }
                Decl::Var(var) => var.decls.iter().find_map(|d| match &d.name {
                    Pat::Ident(i) if &*i.id.sym == name => function_of(d.init.as_deref()?),
                    _ => None,
                }),
                _ => None,
            }
        })
    };
    module.body.iter().find_map(|item| match item {
        ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultDecl(export)) => match &export.decl {
            DefaultDecl::Fn(f) => Some(declared_function(f.ident.as_ref(), &f.function)),
            _ => None,
        },
        ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultExpr(export)) => match uncast(&export.expr)
        {
            Expr::Ident(name) => named(&name.sym),
            expr => function_of(expr),
        },
        _ => None,
    })
}

impl Node {
    /// The data that no plain prop says already.
    fn shown_data(&self) -> Vec<Datum> {
        let plain = |prop: &String| {
            self.attrs.iter().any(|a| match a {
                Attr::Named { name, value, .. } => {
                    name == prop && matches!(value.setting, Setting::Value(_))
                }
                Attr::Spread { .. } => false,
            })
        };
        let coded = self.data.iter().filter(|s| !s.prop.as_ref().is_some_and(plain));
        coded.map(Source::datum).collect()
    }
}

struct Walk<'a> {
    names: Names,
    /// The next function is one that a list calls, and its names are known.
    entering: bool,
    /// Where the element is that a loop draws once for each item, with those and their name.
    drawn: Option<(Range<usize>, Rows, ItemName)>,
    text: &'a str,
    parsed: &'a Parsed,
    fragments: HashSet<String>,
    tree: Tree,
    /// The top-level declaration being read, which starts the ids inside it.
    root: Option<String>,
    parent: Option<usize>,
    slot: Option<Slot>,
    scopes: Vec<usize>,
    next_scope: usize,
    repeated: bool,
}

impl Walk<'_> {
    fn scoped(&mut self, visit: impl FnOnce(&mut Self)) {
        self.scopes.push(self.next_scope);
        self.next_scope += 1;
        visit(self);
        self.scopes.pop();
    }

    fn looped(&mut self, visit: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.repeated, true);
        self.scoped(visit);
        self.repeated = outer;
    }

    /// A loop over something that is not written out.
    fn unknown(&mut self, visit: impl FnOnce(&mut Self)) {
        let around = self.names.enter_unknown();
        self.looped(visit);
        self.names.leave(around);
    }

    fn function(&mut self, params: &[&Pat], visit: impl FnOnce(&mut Self)) {
        if std::mem::take(&mut self.entering) {
            return self.scoped(visit);
        }
        let around = self.names.hide(params);
        self.scoped(visit);
        self.names.leave(around);
    }

    fn rooted(&mut self, name: &str, visit: impl FnOnce(&mut Self)) {
        let outermost = self.root.is_none();
        if outermost {
            self.root = Some(name.to_string());
        }
        visit(self);
        if outermost {
            self.root = None;
        }
    }

    fn code(&self, expr: &Expr) -> String {
        self.text[self.parsed.range(expr.span())].to_string()
    }

    fn setting(&self, expr: &Expr) -> Setting {
        literal(expr).map_or_else(|| Setting::Code(self.code(expr)), Setting::Value)
    }

    fn object(&self, object: &ObjectLit) -> Object {
        let entry = |prop: &PropOrSpread| {
            let range = self.parsed.range(prop.span());
            let opaque = |name| Entry {
                name,
                value_range: range.clone(),
                setting: Setting::Code(self.text[range.clone()].to_string()),
                range: range.clone(),
            };
            let PropOrSpread::Prop(prop) = prop else { return opaque(None) };
            match &**prop {
                Prop::KeyValue(kv) => Entry {
                    name: key_name(&kv.key),
                    range: range.clone(),
                    value_range: self.parsed.range(kv.value.span()),
                    setting: self.setting(&kv.value),
                },
                Prop::Shorthand(ident) => opaque(Some(ident.sym.to_string())),
                _ => opaque(None),
            }
        };
        Object {
            range: self.parsed.range(object.span),
            entries: object.props.iter().map(entry).collect(),
        }
    }

    fn component(&self) -> Option<Component> {
        let (span, params, before) = default_function(&self.parsed.module)?;
        let after = |at: usize, mark: char| {
            self.text[at..].find(mark).map_or(self.text.len(), |i| at + i + 1)
        };
        let props = match params.first() {
            None => Props::None(after(self.parsed.range(before).end, '(')),
            Some(Pat::Object(pattern)) => {
                let taken = pattern.props.iter().map(|prop| {
                    let (name, plain, default) = match prop {
                        ObjectPatProp::Assign(p) => {
                            (Some(p.key.id.sym.to_string()), true, p.value.as_deref())
                        }
                        ObjectPatProp::KeyValue(p) => (key_name(&p.key), false, None),
                        ObjectPatProp::Rest(_) => (None, false, None),
                    };
                    TakenProp {
                        name,
                        plain,
                        range: self.parsed.range(prop.span()),
                        default: default.map(|expr| self.setting(expr)),
                    }
                });
                Props::Named(after(self.parsed.range(pattern.span).start, '{'), taken.collect())
            }
            Some(_) => Props::Whole,
        };
        Some(Component { range: self.parsed.range(span), props })
    }

    fn attr(&self, attr: &JSXAttrOrSpread) -> Attr {
        // A spread's own span may leave its braces out, so they are found from the expression.
        let attr = match attr {
            JSXAttrOrSpread::JSXAttr(attr) => attr,
            JSXAttrOrSpread::SpreadElement(spread) => {
                let inner = self.parsed.range(spread.dot3_token.to(spread.expr.span()));
                let start = self.text[..inner.start].rfind('{').unwrap_or(inner.start);
                let end = self.text[inner.end..].find('}').map_or(inner.end, |i| inner.end + i + 1);
                return Attr::Spread { range: start..end };
            }
        };
        let name = match &attr.name {
            JSXAttrName::Ident(i) => i.sym.to_string(),
            JSXAttrName::JSXNamespacedName(n) => format!("{}:{}", n.ns.sym, n.name.sym),
        };
        let mut object = None;
        let setting = match &attr.value {
            None => Setting::Value(Value::Bool(true)),
            Some(JSXAttrValue::Str(s)) => {
                Setting::Value(Value::String(s.value.to_string_lossy().into_owned()))
            }
            Some(JSXAttrValue::JSXExprContainer(JSXExprContainer {
                expr: JSXExpr::Expr(expr),
                ..
            })) => {
                object = object_of(expr).map(|o| self.object(o));
                self.setting(expr)
            }
            Some(other) => Setting::Code(self.text[self.parsed.range(other.span())].to_string()),
        };
        Attr::Named {
            name,
            range: self.parsed.range(attr.span),
            value: AttrValue { setting, object },
        }
    }

    /// Read the children of an element or a fragment into the container at `container`.
    fn children(&mut self, container: usize, children: &[JSXElementChild]) {
        let outer = self.slot;
        for (unit, child) in children.iter().enumerate() {
            let next = self.tree.nodes.len();
            let kind = match child {
                JSXElementChild::JSXText(text) => match shown_text(&text.value.to_string_lossy()) {
                    t if t.is_empty() => UnitKind::Nothing,
                    t => UnitKind::Text(t),
                },
                JSXElementChild::JSXElement(e) if !self.is_fragment(e) => UnitKind::Element(next),
                JSXElementChild::JSXExprContainer(c) => match &c.expr {
                    JSXExpr::JSXEmptyExpr(_) => UnitKind::Comment,
                    JSXExpr::Expr(expr) => match (&**expr, literal(expr)) {
                        (Expr::Lit(_) | Expr::Tpl(_), Some(Value::String(s))) => {
                            UnitKind::Quoted(s)
                        }
                        (Expr::Arrow(_) | Expr::Fn(_), _) => UnitKind::Render,
                        _ => UnitKind::Code,
                    },
                },
                _ => UnitKind::Code,
            };
            if kind == UnitKind::Code {
                self.shown(container, child);
            }
            let direct = matches!(kind, UnitKind::Element(_));
            let range = self.parsed.range(child.span());
            self.tree.containers[container].units.push(Unit { range, kind });
            self.slot = Some(Slot { container, unit, direct });
            child.visit_with(self);
        }
        self.slot = outer;
    }

    /// Remember where the words come from that a piece of code among the children shows.
    fn shown(&mut self, container: usize, child: &JSXElementChild) {
        let JSXElementChild::JSXExprContainer(JSXExprContainer {
            expr: JSXExpr::Expr(expr), ..
        }) = child
        else {
            return;
        };
        let Some(node) = self.parent.filter(|p| self.tree.nodes[*p].container == container) else {
            return;
        };
        let units = &self.tree.containers[container].units;
        let part = units.iter().filter(|u| u.kind == UnitKind::Code).count();
        let Some((each, mut written)) = self.names.source(self.parsed, expr) else { return };
        for one in &mut written {
            let words = one.as_ref().is_some_and(|w| {
                matches!(w.kind, Kind::Plain(Value::String(_) | Value::Number(_)))
            });
            if !words {
                *one = None;
            }
        }
        if written.iter().any(Option::is_some) {
            self.tree.nodes[node].data.push(Source {
                prop: None,
                part: Some(part),
                sample: None,
                each,
                written,
            });
        }
    }

    fn item_name(&self, item: Option<&Pat>) -> ItemName {
        match item {
            Some(Pat::Ident(name)) => ItemName::Whole(name.id.sym.to_string()),
            Some(Pat::Object(fields)) => ItemName::Fields(self.parsed.range(fields.span).start + 1),
            _ => ItemName::None,
        }
    }

    /// Where the data of the props is written.
    fn data(&self, attrs: &[JSXAttrOrSpread]) -> Vec<Source> {
        let source = |attr: &JSXAttrOrSpread| {
            let JSXAttrOrSpread::JSXAttr(attr) = attr else { return None };
            let JSXAttrName::Ident(name) = &attr.name else { return None };
            let Some(JSXAttrValue::JSXExprContainer(JSXExprContainer {
                expr: JSXExpr::Expr(expr),
                ..
            })) = &attr.value
            else {
                return None;
            };
            let name = name.sym.to_string();
            if matches!(&*name, "key" | "ref" | "style" | "className" | "children" | ID_ATTR) {
                return None;
            }
            let (each, written) = self.names.source(self.parsed, expr)?;
            Some(Source { prop: Some(name), part: None, sample: None, each, written })
        };
        attrs.iter().filter_map(source).collect()
    }

    fn container(&mut self, start: usize) -> usize {
        let scope = *self.scopes.last().unwrap_or(&0);
        self.tree.containers.push(Container { start, units: vec![], scope });
        self.tree.containers.len() - 1
    }

    fn is_fragment(&self, element: &JSXElement) -> bool {
        self.fragments.contains(&element_name(&element.opening.name))
    }

    /// Props are read outside any child position: JSX in a prop is not a child of what is around.
    fn attrs(&mut self, attrs: &[JSXAttrOrSpread]) {
        let outer = self.slot.take();
        for attr in attrs {
            if let JSXAttrOrSpread::JSXAttr(JSXAttr { value: Some(JSXAttrValue::Str(s)), .. }) =
                attr
            {
                self.tree.verbatim.push(self.parsed.range(s.span));
            }
            attr.visit_with(self);
        }
        self.slot = outer;
    }
}

/// Methods that call a function once per item.
const LOOPS: [&str; 5] = ["map", "flatMap", "forEach", "reduce", "from"];

impl Visit for Walk<'_> {
    fn visit_jsx_element(&mut self, element: &JSXElement) {
        let range = self.parsed.range(element.span);
        let opening = &element.opening;
        if self.is_fragment(element) {
            let container = self.container(range.start);
            self.attrs(&opening.attrs);
            return self.children(container, &element.children);
        }
        let head = match &opening.type_args {
            Some(args) => args.span,
            None => opening.name.span(),
        };
        let container = self.container(range.start);
        // Only the element that is the child itself is direct, not what an expression holds.
        let slot = self.slot.map(|slot| Slot {
            direct: slot.direct
                && self.tree.containers[slot.container].units[slot.unit].range == range,
            ..slot
        });
        let (rows, item) = match self.drawn.take_if(|(at, ..)| *at == range) {
            Some((_, rows, item)) => (vec![(None, rows)], item),
            None => Default::default(),
        };
        let node = Node {
            id: String::new(),
            pinned: false,
            name: element_name(&opening.name),
            head_end: self.parsed.range(head).end,
            opening_end: self.parsed.range(opening.span).end,
            closing_start: element.closing.as_ref().map(|c| self.parsed.range(c.span).start),
            attrs: opening.attrs.iter().map(|a| self.attr(a)).collect(),
            parent: self.parent,
            container,
            slot,
            repeated: self.repeated,
            data: self.data(&opening.attrs),
            rows,
            item,
            root: self.root.clone().unwrap_or_else(|| "file".into()),
            range,
        };
        self.tree.nodes.push(node);
        let outer = self.parent.replace(self.tree.nodes.len() - 1);
        self.attrs(&opening.attrs);
        self.children(container, &element.children);
        self.parent = outer;
    }

    fn visit_jsx_fragment(&mut self, fragment: &JSXFragment) {
        let container = self.container(self.parsed.range(fragment.span).start);
        self.children(container, &fragment.children);
    }

    fn visit_tpl(&mut self, tpl: &Tpl) {
        self.tree.verbatim.push(self.parsed.range(tpl.span));
        tpl.visit_children_with(self);
    }

    fn visit_fn_decl(&mut self, decl: &FnDecl) {
        self.rooted(&decl.ident.sym, |w| decl.visit_children_with(w));
    }

    fn visit_class_decl(&mut self, decl: &ClassDecl) {
        self.rooted(&decl.ident.sym, |w| decl.visit_children_with(w));
    }

    fn visit_var_declarator(&mut self, decl: &VarDeclarator) {
        match &decl.name {
            Pat::Ident(name) => self.rooted(&name.id.sym, |w| decl.visit_children_with(w)),
            _ => decl.visit_children_with(self),
        }
    }

    fn visit_export_default_decl(&mut self, decl: &ExportDefaultDecl) {
        let name = match &decl.decl {
            DefaultDecl::Fn(f) => f.ident.as_ref(),
            DefaultDecl::Class(c) => c.ident.as_ref(),
            DefaultDecl::TsInterfaceDecl(_) => None,
        };
        let name = name.map_or("default".to_string(), |i| i.sym.to_string());
        self.rooted(&name, |w| decl.visit_children_with(w));
    }

    fn visit_export_default_expr(&mut self, expr: &ExportDefaultExpr) {
        self.rooted("default", |w| expr.visit_children_with(w));
    }

    fn visit_call_expr(&mut self, call: &CallExpr) {
        let loops = matches!(&call.callee, Callee::Expr(callee) if matches!(&**callee,
            Expr::Member(MemberExpr { prop: MemberProp::Ident(name), .. })
                if LOOPS.contains(&&*name.sym)));
        call.callee.visit_with(self);
        if !loops {
            return call.args.visit_with(self);
        }
        let mapped = match (&call.callee, call.args.first()) {
            (Callee::Expr(callee), Some(ExprOrSpread { spread: None, expr })) => match &**callee {
                Expr::Member(MemberExpr { obj, prop: MemberProp::Ident(name), .. })
                    if &*name.sym == "map" && matches!(&**expr, Expr::Arrow(_) | Expr::Fn(_)) =>
                {
                    Some((obj, expr))
                }
                _ => None,
            },
            _ => None,
        };
        let around = match mapped {
            Some((list, function)) => {
                self.entering = true;
                let around = self.names.enter(self.parsed, list, function);
                let rows = std::mem::take(&mut self.names.rows);
                self.drawn = drawn_by(function)
                    .filter(|_| !rows.lists.is_empty())
                    .map(|(span, item)| (self.parsed.range(span), rows, self.item_name(item)));
                around
            }
            None => self.names.enter_unknown(),
        };
        self.looped(|w| call.args.visit_with(w));
        self.entering = false;
        self.names.leave(around);
    }

    fn visit_opt_call(&mut self, call: &OptCall) {
        let loops = match &*call.callee {
            Expr::Member(MemberExpr { prop: MemberProp::Ident(name), .. }) => {
                LOOPS.contains(&&*name.sym)
            }
            Expr::OptChain(chain) => matches!(&*chain.base,
                OptChainBase::Member(MemberExpr { prop: MemberProp::Ident(name), .. })
                    if LOOPS.contains(&&*name.sym)),
            _ => false,
        };
        call.callee.visit_with(self);
        if loops {
            self.unknown(|w| call.args.visit_with(w));
        } else {
            call.args.visit_with(self);
        }
    }

    fn visit_function(&mut self, f: &Function) {
        let params: Vec<&Pat> = f.params.iter().map(|p| &p.pat).collect();
        self.function(&params, |w| f.visit_children_with(w));
    }

    fn visit_arrow_expr(&mut self, f: &ArrowExpr) {
        let params: Vec<&Pat> = f.params.iter().collect();
        self.function(&params, |w| f.visit_children_with(w));
    }

    fn visit_function_body(&mut self, body: &FunctionBody) {
        let around = self.names.enter_block(&body.stmts);
        body.visit_children_with(self);
        self.names.leave(around);
    }

    fn visit_block_stmt(&mut self, block: &BlockStmt) {
        let around = self.names.enter_block(&block.stmts);
        self.scoped(|w| block.visit_children_with(w));
        self.names.leave(around);
    }

    fn visit_class(&mut self, class: &Class) {
        self.scoped(|w| class.visit_children_with(w));
    }

    fn visit_switch_stmt(&mut self, stmt: &SwitchStmt) {
        self.scoped(|w| stmt.visit_children_with(w));
    }

    fn visit_for_stmt(&mut self, stmt: &ForStmt) {
        self.unknown(|w| stmt.visit_children_with(w));
    }

    fn visit_for_in_stmt(&mut self, stmt: &ForInStmt) {
        self.unknown(|w| stmt.visit_children_with(w));
    }

    fn visit_for_of_stmt(&mut self, stmt: &ForOfStmt) {
        self.unknown(|w| stmt.visit_children_with(w));
    }

    fn visit_while_stmt(&mut self, stmt: &WhileStmt) {
        self.unknown(|w| stmt.visit_children_with(w));
    }

    fn visit_do_while_stmt(&mut self, stmt: &DoWhileStmt) {
        self.unknown(|w| stmt.visit_children_with(w));
    }
}
