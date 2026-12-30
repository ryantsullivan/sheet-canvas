//! Plain data that code gives to an element: `data={rows}`, `{row.name}` in a loop over a list that is
//! written out, `new Date(2030, 4, 14)`. The data can be changed where it is written.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use swc_common::{DUMMY_SP, SourceMapper, Spanned};
use swc_ecma_ast::*;
use swc_ecma_visit::{Visit, VisitWith};

use crate::changed::changed_names;
use crate::parse::Parsed;
use crate::tree::{key_name, literal, uncast};

/// Data that code gives to an element, and that [`crate::Edit::SetData`] can change. A date is
/// `{ "$date": "2030-05-14" }`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Datum {
    /// The prop that takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prop: Option<String>,
    /// Or which of the pieces of code among the children of the element shows it, in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<usize>,
    /// The set of sample data that it comes from, for data that changes with the set that is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<String>,
    /// True when every copy that a loop draws has its own, in order. Otherwise there is one value.
    pub each: bool,
    /// Null for a copy whose value is not plain.
    pub values: Vec<Value>,
}

/// The key of a date among plain data.
const DATE: &str = "$date";
/// A loop over more than this is left to code.
const MOST: usize = 1000;

/// Data as it is written, with the place of every part of it.
#[derive(Clone, Debug)]
pub(crate) struct Written {
    pub range: Range<usize>,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub(crate) enum Kind {
    Plain(Value),
    /// `new Date(…)`, with the place of its day when that can be written alone.
    Date(String, Option<Day>),
    List(Vec<Written>),
    Fields(Vec<Field>),
}

/// Where the day of a date stands.
#[derive(Clone, Debug)]
pub(crate) enum Day {
    /// As a year, a month and a day: `2030, 4, 14`.
    Numbers(Range<usize>),
    /// In a text, before the time: `2030-05-14T09:30`.
    Text(Range<usize>),
}

#[derive(Clone, Debug)]
pub(crate) struct Field {
    pub name: String,
    pub range: Range<usize>,
    pub value: Written,
}

impl Written {
    pub fn value(&self) -> Value {
        match &self.kind {
            Kind::Plain(value) => value.clone(),
            Kind::Date(day, _) => json!({ DATE: day }),
            Kind::List(items) => items.iter().map(Written::value).collect(),
            Kind::Fields(fields) => fields
                .iter()
                .map(|f| (f.name.clone(), f.value.value()))
                .collect::<Map<_, _>>()
                .into(),
        }
    }
}

/// Where one [`Datum`] is written. `None` for a copy whose value is not plain.
#[derive(Clone)]
pub(crate) struct Source {
    pub prop: Option<String>,
    pub part: Option<usize>,
    pub sample: Option<String>,
    pub each: bool,
    pub written: Vec<Option<Written>>,
}

impl Source {
    pub fn datum(&self) -> Datum {
        let value = |w: &Option<Written>| w.as_ref().map_or(Value::Null, Written::value);
        Datum {
            prop: self.prop.clone(),
            part: self.part,
            sample: self.sample.clone(),
            each: self.each,
            values: self.written.iter().map(value).collect(),
        }
    }
}

/// The day in `{ "$date": "2030-05-14" }`, when it is one.
pub(crate) fn day_of(value: &Value) -> Option<(i64, i64, i64)> {
    let object = value.as_object().filter(|o| o.len() == 1)?;
    let mut parts = object.get(DATE)?.as_str()?.split('-');
    let mut next = |digits: usize| {
        parts
            .next()
            .filter(|p| p.len() == digits && p.bytes().all(|b| b.is_ascii_digit()))?
            .parse()
            .ok()
    };
    let (year, month, day): (i64, i64, i64) = (next(4)?, next(2)?, next(2)?);
    let real = parts.next().is_none() && (1..=12).contains(&month);
    // `new Date(99, …)` is in 1999.
    (real && year >= 100 && (1..=days_in(year, month)).contains(&day)).then_some((year, month, day))
}

/// Whether there is a date, or what should be one, anywhere in `value`.
pub(crate) fn has_date(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(has_date),
        Value::Object(map) => map.contains_key(DATE) || map.values().any(has_date),
        _ => false,
    }
}

/// Whether everything that is marked as a date is one.
pub(crate) fn dates_hold(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().all(dates_hold),
        Value::Object(map) if map.contains_key(DATE) => day_of(value).is_some(),
        Value::Object(map) => map.values().all(dates_hold),
        _ => true,
    }
}

fn days_in(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn is_name(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Ident(i) if &*i.sym == name)
}

/// One item of a list that a loop goes through, as it is written.
#[derive(Clone, Debug)]
pub(crate) struct Listed {
    pub range: Range<usize>,
    /// The last thing in it, when it is an object, and its fields with the places of their values.
    pub last: Option<Range<usize>>,
    pub fields: Vec<(String, Range<usize>)>,
}

/// One round of a loop: which item of which list it is for.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub list: Range<usize>,
    pub items: Rc<Vec<Listed>>,
    pub at: usize,
}

/// All rounds of a loop, and where each list is that it goes through, also one with nothing in it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Rows {
    pub all: Vec<Row>,
    pub lists: Vec<Range<usize>>,
}

/// What the names of the loops around stand for, in one round of them.
type Round = HashMap<String, Item>;

/// Something a name stands for, with the round that the names in it belong to.
#[derive(Clone)]
pub(crate) struct Item {
    expr: Rc<Expr>,
    round: Rc<Round>,
}

/// The rounds of the loops around. None in a loop over something that is not known.
type Rounds = Option<Vec<Rc<Round>>>;

/// What the names of a file stand for, as far as they are plain data.
pub(crate) struct Names {
    given: HashMap<String, Rc<Expr>>,
    /// Names whose data code changes, which can also be those of a loop.
    changed: HashSet<String>,
    /// `Date` is a name of the file's own.
    dated: bool,
    /// Each round of the loops around. None in a loop over something else.
    rounds: Rounds,
    /// The item that each of the rounds is for, of the loop that was gone into last.
    pub rows: Rows,
}

impl Names {
    /// With the names that stand for one set of `samples`, when `sample` names it.
    pub fn new(module: &Module, bound: impl Fn(&str) -> usize, sample: Option<&str>) -> Self {
        let mut found = Given::default();
        module.visit_with(&mut found);
        if let Some(sample) = sample
            && let Some(props) = component_props(module)
        {
            let set = part_of(&Expr::Ident(Ident::from("samples")), sample);
            let value = Box::new(set);
            let key = PropName::Ident(IdentName::from("sample"));
            let prop = PropOrSpread::Prop(Box::new(Prop::KeyValue(KeyValueProp { key, value })));
            let given = ObjectLit { span: DUMMY_SP, props: vec![prop] };
            found.take(props, &Expr::Object(given));
        }
        let Given(mut consts) = found;
        let changed = changed_names(module);
        // A name that is bound twice may be the other one, and a list that code changes is not as written.
        consts.retain(|name, _| bound(name) == 1 && !changed.contains(name));
        let rounds = Some(vec![Rc::default()]);
        Self { given: consts, changed, dated: bound("Date") > 0, rounds, rows: Rows::default() }
    }

    /// Follow names and fields to where the data is written. The names in that belong to the round that
    /// comes with it.
    fn follow(&self, expr: &Rc<Expr>, round: &Rc<Round>, depth: usize) -> Option<Item> {
        if depth > 20 {
            return None;
        }
        match uncast(expr) {
            Expr::Ident(name) => {
                if let Some(item) = round.get(&*name.sym) {
                    return self.follow(&item.expr, &item.round, depth + 1);
                }
                // One of a loop is among the names of its round.
                self.follow(self.given.get(&*name.sym)?, &Rc::default(), depth + 1)
            }
            Expr::Member(member) => {
                let held = self.follow(&Rc::new((*member.obj).clone()), round, depth + 1)?;
                let part = match (uncast(&held.expr), &member.prop) {
                    (Expr::Object(object), prop) => {
                        let name = match prop {
                            MemberProp::Ident(name) => name.sym.to_string(),
                            MemberProp::Computed(c) => match uncast(&c.expr) {
                                Expr::Lit(Lit::Str(s)) => s.value.as_str()?.to_string(),
                                _ => return None,
                            },
                            MemberProp::PrivateName(_) => return None,
                        };
                        field(object, &name)?
                    }
                    (Expr::Array(array), MemberProp::Computed(c)) => match uncast(&c.expr) {
                        Expr::Lit(Lit::Num(n)) if n.value.fract() == 0.0 && n.value >= 0.0 => {
                            items(array)?.get(n.value as usize)?.clone()
                        }
                        _ => return None,
                    },
                    _ => return None,
                };
                self.follow(&part, &held.round, depth + 1)
            }
            _ => Some(Item { expr: expr.clone(), round: round.clone() }),
        }
    }

    /// Where the data of an expression is written, once or for each round of the loops around.
    pub fn source(&self, parsed: &Parsed, expr: &Expr) -> Option<(bool, Vec<Option<Written>>)> {
        // Anything else is code, or holds plain data that a prop has straight.
        let data = matches!(
            uncast(expr),
            Expr::Ident(_) | Expr::Member(_) | Expr::Array(_) | Expr::Object(_) | Expr::New(_)
        );
        if !data {
            return None;
        }
        let expr = Rc::new(expr.clone());
        let none = Rc::default();
        let written = |found: Item| self.written(parsed, &found.expr);
        // A name of the file is bound once, so no loop can have given it.
        if let Some(found) = self.follow(&expr, &none, 0) {
            return Some((false, vec![Some(written(found)?)]));
        }
        let rounds = self.rounds.as_ref()?;
        let all: Vec<_> =
            rounds.iter().map(|round| self.follow(&expr, round, 0).and_then(written)).collect();
        all.iter().any(Option::is_some).then_some((true, all))
    }

    fn written(&self, parsed: &Parsed, expr: &Expr) -> Option<Written> {
        let expr = uncast(expr);
        let range = parsed.range(expr.span());
        let kind = match expr {
            Expr::Array(array) => {
                let all = items(array)?;
                Kind::List(all.iter().map(|e| self.written(parsed, e)).collect::<Option<_>>()?)
            }
            Expr::Object(object) => {
                let mut fields: Vec<Field> = vec![];
                for prop in &object.props {
                    let PropOrSpread::Prop(prop) = prop else { return None };
                    let Prop::KeyValue(kv) = &**prop else { return None };
                    let name = key_name(&kv.key)?;
                    if name == DATE || fields.iter().any(|f| f.name == name) {
                        return None;
                    }
                    let value = self.written(parsed, &kv.value)?;
                    fields.push(Field { name, range: parsed.range(kv.span()), value });
                }
                Kind::Fields(fields)
            }
            Expr::New(new) if !self.dated && is_name(&new.callee, "Date") => {
                let args = new.args.as_deref()?;
                if args.iter().any(|a| a.spread.is_some()) {
                    return None;
                }
                let whole = |i: usize| literal(&args.get(i)?.expr)?.as_i64();
                let (day, place) = match args {
                    [only] => {
                        let text = literal(&only.expr)?.as_str()?.to_string();
                        let day = text.get(..10)?.to_string();
                        // A day alone is midnight far away, which can be another day here. So that one is
                        // written with numbers instead. One with a time keeps what stands after its day.
                        let time = &text[day.len()..];
                        // `T00:00:00.000Z` is the same moment as the day alone.
                        let midnight =
                            time.ends_with('Z') && time.chars().all(|c| "T0:.Z".contains(c));
                        let place = if time.is_empty() || midnight {
                            None
                        } else {
                            let span = only.expr.span();
                            let start = parsed.range(span).start + 1;
                            let written = parsed.source_map.span_to_snippet(span).ok()?;
                            if written.get(1..1 + day.len()) != Some(&day) {
                                return None;
                            }
                            Some(Day::Text(start..start + day.len()))
                        };
                        (day, place)
                    }
                    [first, .., last] => {
                        let last = args.get(2).unwrap_or(last);
                        let day = if args.len() > 2 { whole(2)? } else { 1 };
                        let place = parsed.range(first.span()).start..parsed.range(last.span()).end;
                        (
                            format!("{:04}-{:02}-{day:02}", whole(0)?, whole(1)? + 1),
                            Some(Day::Numbers(place)),
                        )
                    }
                    [] => return None,
                };
                day_of(&json!({ DATE: day }))?;
                Kind::Date(day, place)
            }
            expr => Kind::Plain(literal(expr)?),
        };
        Some(Written { range, kind })
    }

    /// Go into a function that a list calls with each of its items: `rows.map((row) => …)`.
    /// Gives the rounds around, for [`Names::leave`].
    pub fn enter(&mut self, parsed: &Parsed, list: &Expr, function: &Expr) -> Rounds {
        let params: Vec<&Pat> = match function {
            Expr::Arrow(f) => f.params.iter().collect(),
            Expr::Fn(f) => f.function.params.iter().map(|p| &p.pat).collect(),
            _ => vec![],
        };
        let list = Rc::new(list.clone());
        let mut rows = Rows::default();
        let next = self.rounds.as_ref().and_then(|rounds| {
            let mut next = vec![];
            for round in rounds {
                let found = self.follow(&list, round, 0)?;
                let Expr::Array(array) = uncast(&found.expr) else { return None };
                let all = items(array)?;
                let listed = Rc::new(all.iter().map(|e| listed(parsed, e)).collect::<Vec<_>>());
                let list = parsed.range(array.span);
                rows.lists.push(list.clone());
                rows.all.extend((0..all.len()).map(|at| Row {
                    list: list.clone(),
                    items: listed.clone(),
                    at,
                }));
                for expr in all {
                    let mut names = without(round, &params);
                    if let Some(first) = params.first() {
                        self.bind(&mut names, first, Item { expr, round: found.round.clone() });
                    }
                    next.push(Rc::new(names));
                }
                if next.len() > MOST {
                    return None;
                }
            }
            Some(next)
        });
        self.rows = if next.is_some() { rows } else { Rows::default() };
        std::mem::replace(&mut self.rounds, next)
    }

    /// Go into a loop over something that is not known.
    pub fn enter_unknown(&mut self) -> Rounds {
        self.rounds.take()
    }

    pub fn leave(&mut self, rounds: Rounds) {
        self.rounds = rounds;
    }

    fn bind(&self, names: &mut Round, pattern: &Pat, item: Item) {
        let mut insert = |name: String, item: Item| {
            if !self.changed.contains(&name) {
                names.insert(name, item);
            }
        };
        match pattern {
            Pat::Ident(name) => insert(name.id.sym.to_string(), item),
            Pat::Object(pattern) => {
                let Some(held) = self.follow(&item.expr, &item.round, 0) else { return };
                let Expr::Object(object) = uncast(&held.expr) else { return };
                for prop in &pattern.props {
                    let (key, name) = match prop {
                        ObjectPatProp::Assign(p) if p.value.is_none() => {
                            (Some(p.key.id.sym.to_string()), p.key.id.sym.to_string())
                        }
                        ObjectPatProp::KeyValue(p) => match &*p.value {
                            Pat::Ident(name) => (key_name(&p.key), name.id.sym.to_string()),
                            _ => continue,
                        },
                        _ => continue,
                    };
                    if let Some(expr) = key.and_then(|key| field(object, &key)) {
                        insert(name, Item { expr, round: held.round.clone() });
                    }
                }
            }
            _ => {}
        }
    }

    /// Go into any other function, whose parameters hide names of the loops around.
    pub fn hide(&mut self, params: &[&Pat]) -> Rounds {
        let next = self
            .rounds
            .as_ref()
            .map(|rounds| rounds.iter().map(|round| Rc::new(without(round, params))).collect());
        std::mem::replace(&mut self.rounds, next)
    }

    /// Go into a block or the body of a function. What it declares hides names of the loops around, and
    /// its constants are worked out with the items of this round.
    pub fn enter_block(&mut self, stmts: &[Stmt]) -> Rounds {
        let mut declared: Vec<String> = vec![];
        let mut consts = vec![];
        for decl in stmts.iter().filter_map(Stmt::as_decl) {
            match decl {
                Decl::Var(var) => {
                    declared.extend(var.decls.iter().flat_map(|d| names_in(&d.name)));
                    consts.extend(var.decls.iter().flat_map(|d| names_in(&d.name)));
                }
                Decl::Fn(f) => declared.push(f.ident.sym.to_string()),
                Decl::Class(c) => declared.push(c.ident.sym.to_string()),
                _ => {}
            }
        }
        let next = self.rounds.as_ref().map(|rounds| {
            let inside = |round: &Rc<Round>| {
                if round.is_empty() || declared.is_empty() {
                    return round.clone();
                }
                let mut round = Round::clone(round);
                round.retain(|name, _| !declared.contains(name));
                let mut round = Rc::new(round);
                for name in &consts {
                    if let Some(expr) = self.given.get(name) {
                        let item = Item { expr: expr.clone(), round: round.clone() };
                        Rc::make_mut(&mut round).insert(name.clone(), item);
                    }
                }
                round
            };
            rounds.iter().map(inside).collect()
        });
        std::mem::replace(&mut self.rounds, next)
    }
}

/// The names of a round but for those that some parameters hide.
fn without(round: &Round, params: &[&Pat]) -> Round {
    let hidden: Vec<String> = params.iter().flat_map(|p| names_in(p)).collect();
    let kept = round.iter().filter(|(name, _)| !hidden.contains(name));
    kept.map(|(name, item)| (name.clone(), item.clone())).collect()
}

/// The value a field of an object is written with.
fn field(object: &ObjectLit, name: &str) -> Option<Rc<Expr>> {
    let mut found = None;
    for prop in &object.props {
        // A spread may set it too.
        let PropOrSpread::Prop(prop) = prop else { return None };
        if let Prop::KeyValue(kv) = &**prop
            && key_name(&kv.key).as_deref() == Some(name)
        {
            found = Some(Rc::new((*kv.value).clone()));
        }
    }
    found
}

fn listed(parsed: &Parsed, item: &Expr) -> Listed {
    let range = parsed.range(item.span());
    let Expr::Object(object) = uncast(item) else {
        return Listed { range, last: None, fields: vec![] };
    };
    let field = |prop: &PropOrSpread| {
        let kv = prop.as_prop()?.as_key_value()?;
        Some((key_name(&kv.key)?, parsed.range(kv.value.span())))
    };
    Listed {
        range,
        last: object.props.last().map(|p| parsed.range(p.span())),
        fields: object.props.iter().filter_map(field).collect(),
    }
}

fn items(array: &ArrayLit) -> Option<Vec<Rc<Expr>>> {
    let item = |e: &Option<ExprOrSpread>| {
        let e = e.as_ref().filter(|e| e.spread.is_none())?;
        Some(Rc::new((*e.expr).clone()))
    };
    array.elems.iter().map(item).collect()
}

pub(crate) fn names_in(pattern: &Pat) -> Vec<String> {
    struct Bound(Vec<String>);
    impl Visit for Bound {
        fn visit_binding_ident(&mut self, ident: &BindingIdent) {
            self.0.push(ident.id.sym.to_string());
        }
        fn visit_assign_pat_prop(&mut self, prop: &AssignPatProp) {
            self.0.push(prop.key.id.sym.to_string());
        }
        fn visit_expr(&mut self, _: &Expr) {}
    }
    let mut names = Bound(vec![]);
    pattern.visit_with(&mut names);
    names.0
}

/// The names of the sets that a file exports as `samples`.
pub(crate) fn sample_sets(module: &Module) -> Vec<String> {
    let exported = module.body.iter().find_map(|item| {
        let decl = item.as_module_decl()?.as_export_decl()?.decl.as_var()?;
        let named = |d: &&VarDeclarator| d.name.as_ident().is_some_and(|n| &*n.id.sym == "samples");
        decl.decls.iter().find(named)?.init.as_deref()
    });
    let Some(Expr::Object(sets)) = exported.map(uncast) else { return vec![] };
    let name = |prop: &PropOrSpread| key_name(&prop.as_prop()?.as_key_value()?.key);
    sets.props.iter().filter_map(name).collect()
}

/// What the component that a file exports calls its props.
fn component_props(module: &Module) -> Option<&Pat> {
    fn of(expr: &Expr) -> Option<&Pat> {
        match uncast(expr) {
            Expr::Arrow(f) => f.params.first(),
            Expr::Fn(f) => f.function.params.first().map(|p| &p.pat),
            _ => None,
        }
    }
    let exported =
        module.body.iter().filter_map(ModuleItem::as_module_decl).find_map(|d| match d {
            ModuleDecl::ExportDefaultDecl(d) => Some(Err(d.decl.as_fn_expr()?)),
            ModuleDecl::ExportDefaultExpr(e) => Some(Ok(uncast(&e.expr))),
            _ => None,
        })?;
    let name = match exported {
        Err(function) => return function.function.params.first().map(|p| &p.pat),
        Ok(Expr::Ident(name)) => &name.sym,
        Ok(expr) => return of(expr),
    };
    module.body.iter().find_map(|item| {
        let decl = match item {
            ModuleItem::Stmt(Stmt::Decl(decl)) => decl,
            ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(e)) => &e.decl,
            _ => return None,
        };
        match decl {
            Decl::Fn(f) if f.ident.sym == *name => f.function.params.first().map(|p| &p.pat),
            Decl::Var(var) => {
                let named =
                    |d: &&VarDeclarator| d.name.as_ident().is_some_and(|n| n.id.sym == *name);
                of(var.decls.iter().find(named)?.init.as_deref()?)
            }
            _ => None,
        }
    })
}

/// `expr.name`.
fn part_of(expr: &Expr, name: &str) -> Expr {
    Expr::Member(MemberExpr {
        span: DUMMY_SP,
        obj: Box::new(expr.clone()),
        prop: MemberProp::Ident(IdentName::from(name)),
    })
}

/// Every `const name = data`, and `const { name } = data`.
#[derive(Default)]
struct Given(HashMap<String, Rc<Expr>>);

impl Given {
    /// Tie the names of a pattern to what they get of `expr`. One with a default counts only while there
    /// is something to get, since [`Names::follow`] finds nothing otherwise.
    fn take(&mut self, pattern: &Pat, expr: &Expr) {
        match pattern {
            Pat::Ident(name) => {
                self.0.insert(name.id.sym.to_string(), Rc::new(expr.clone()));
            }
            Pat::Assign(with) => self.take(&with.left, expr),
            Pat::Object(object) => {
                for prop in &object.props {
                    match prop {
                        ObjectPatProp::Assign(p) => {
                            let name = p.key.id.sym.to_string();
                            self.0.insert(name.clone(), Rc::new(part_of(expr, &name)));
                        }
                        ObjectPatProp::KeyValue(p) => {
                            if let Some(name) = key_name(&p.key) {
                                self.take(&p.value, &part_of(expr, &name));
                            }
                        }
                        ObjectPatProp::Rest(_) => {}
                    }
                }
            }
            _ => {}
        }
    }
}

impl Visit for Given {
    fn visit_var_decl(&mut self, decl: &VarDecl) {
        for one in decl.decls.iter().filter(|_| decl.kind == VarDeclKind::Const) {
            if let Some(value) = &one.init
                && !matches!(uncast(value), Expr::Arrow(_) | Expr::Fn(_) | Expr::Call(_))
            {
                self.take(&one.name, value);
            }
        }
        decl.visit_children_with(self);
    }
}
