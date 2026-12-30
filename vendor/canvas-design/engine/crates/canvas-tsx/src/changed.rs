//! The names whose data code changes, straight or through another name: `rows.sort()`,
//! `const s = rows; s.sort()`, `rows.forEach((r) => { r.nights *= 2; })`. When in doubt a name counts as
//! changed, since its data is then only left to code.

use std::collections::{HashMap, HashSet};

use swc_ecma_ast::*;
use swc_ecma_visit::{Visit, VisitWith};

use crate::data::names_in;
use crate::tree::uncast;

/// Methods that change what they are called on.
const CHANGES: [&str; 9] =
    ["sort", "reverse", "push", "pop", "shift", "unshift", "splice", "fill", "copyWithin"];
/// Methods that give a new list or object with the same things in it.
const COPIES: [&str; 14] = [
    "slice",
    "filter",
    "map",
    "flatMap",
    "flat",
    "concat",
    "toSorted",
    "toReversed",
    "toSpliced",
    "with",
    "values",
    "entries",
    "keys",
    "from",
];

/// How what an expression gives hangs together with a name in it.
#[derive(Clone, Copy, PartialEq)]
enum Tie {
    /// It is the same thing: `rows`.
    Same,
    /// It is a part of it: `rows[0]`.
    Part,
    /// It is a new thing with the same parts: `[...rows]`.
    Copy,
}

type Ties = Vec<(String, Tie)>;

fn parts(ties: Ties) -> Ties {
    ties.into_iter().map(|(name, _)| (name, Tie::Part)).collect()
}

fn copies(ties: Ties) -> Ties {
    ties.into_iter().map(|(name, _)| (name, Tie::Copy)).collect()
}

/// The names that a change of what `expr` gives can reach.
fn ties(expr: &Expr) -> Ties {
    let args =
        |args: &[ExprOrSpread]| -> Ties { args.iter().flat_map(|a| ties(&a.expr)).collect() };
    match uncast(expr) {
        Expr::Ident(name) => vec![(name.sym.to_string(), Tie::Same)],
        Expr::Member(member) => parts(ties(&member.obj)),
        Expr::TsNonNull(e) => ties(&e.expr),
        Expr::Cond(e) => [ties(&e.cons), ties(&e.alt)].concat(),
        Expr::Bin(e) => [ties(&e.left), ties(&e.right)].concat(),
        Expr::Seq(e) => e.exprs.last().map(|e| ties(e)).unwrap_or_default(),
        Expr::Assign(e) => ties(&e.right),
        Expr::Await(e) => ties(&e.arg),
        Expr::Array(e) => {
            copies(e.elems.iter().flatten().flat_map(|e| ties(&e.expr)).collect::<Ties>())
        }
        Expr::Object(e) => {
            let held = |prop: &PropOrSpread| match prop {
                PropOrSpread::Spread(e) => ties(&e.expr),
                PropOrSpread::Prop(prop) => match &**prop {
                    Prop::Shorthand(name) => vec![(name.sym.to_string(), Tie::Same)],
                    Prop::KeyValue(kv) => ties(&kv.value),
                    _ => vec![],
                },
            };
            copies(e.props.iter().flat_map(held).collect())
        }
        Expr::New(e) => copies(args(e.args.as_deref().unwrap_or_default())),
        Expr::Call(e) => match &e.callee {
            Callee::Expr(callee) => called(callee, &e.args),
            _ => vec![],
        },
        Expr::OptChain(e) => match &*e.base {
            OptChainBase::Member(member) => parts(ties(&member.obj)),
            OptChainBase::Call(call) => called(&call.callee, &call.args),
        },
        _ => vec![],
    }
}

fn called(callee: &Expr, args: &[ExprOrSpread]) -> Ties {
    let given = args.iter().flat_map(|a| ties(&a.expr));
    match method(callee) {
        Some((object, name)) => {
            let all = ties(object).into_iter().chain(given).collect();
            if COPIES.contains(&name) { copies(all) } else { all }
        }
        None if matches!(uncast(callee), Expr::Ident(f) if &*f.sym == "structuredClone") => vec![],
        None => given.collect(),
    }
}

/// What a method is called on, and its name.
fn method(callee: &Expr) -> Option<(&Expr, &str)> {
    let member = match uncast(callee) {
        Expr::Member(member) => member,
        Expr::OptChain(chain) => match &*chain.base {
            OptChainBase::Member(member) => member,
            OptChainBase::Call(_) => return None,
        },
        Expr::TsNonNull(e) => return method(&e.expr),
        _ => return None,
    };
    let name = match &member.prop {
        MemberProp::Ident(name) => &*name.sym,
        MemberProp::Computed(c) => match uncast(&c.expr) {
            Expr::Lit(Lit::Str(s)) => s.value.as_str()?,
            _ => return None,
        },
        MemberProp::PrivateName(_) => return None,
    };
    Some((&member.obj, name))
}

/// The names of each parameter of a function that is written here.
fn parameters(expr: &Expr) -> Option<Vec<Vec<(String, Tie)>>> {
    match uncast(expr) {
        Expr::Arrow(f) => Some(f.params.iter().map(taken).collect()),
        Expr::Fn(f) => Some(f.function.params.iter().map(|p| taken(&p.pat)).collect()),
        _ => None,
    }
}

/// The names of a pattern, and whether each is all that it takes or a part.
fn taken(pattern: &Pat) -> Ties {
    match pattern {
        Pat::Ident(name) => vec![(name.id.sym.to_string(), Tie::Same)],
        Pat::Assign(p) => taken(&p.left),
        pattern => names_in(pattern).into_iter().map(|name| (name, Tie::Part)).collect(),
    }
}

#[derive(Default)]
struct Changes {
    /// Names that are given another value.
    set: HashSet<String>,
    /// Names whose data is changed, and whether a part of it is.
    changed: Vec<(String, bool)>,
    /// What each name is tied to.
    tied: HashMap<String, Ties>,
    functions: HashMap<String, Vec<Ties>>,
    /// Calls of a function by its name, with what each parameter is given. The last goes for all others.
    calls: Vec<(String, Vec<Ties>)>,
}

/// The names in a file whose data is not as it is written.
pub(crate) fn changed_names(module: &Module) -> HashSet<String> {
    let mut found = Changes::default();
    module.visit_with(&mut found);
    for (name, given) in std::mem::take(&mut found.calls) {
        for (i, names) in found.functions.get(&name).cloned().unwrap_or_default().iter().enumerate()
        {
            if let Some(from) = given.get(i).or(given.last()) {
                found.tie(names, from);
            }
        }
    }
    let Changes { set, changed: mut next, tied, .. } = found;
    let mut all: HashSet<(String, bool)> = HashSet::new();
    while let Some((name, part)) = next.pop() {
        if !all.insert((name.clone(), part)) {
            continue;
        }
        for (from, tie) in tied.get(&name).into_iter().flatten() {
            match tie {
                Tie::Same => next.push((from.clone(), part)),
                Tie::Part => next.push((from.clone(), true)),
                Tie::Copy if part => next.push((from.clone(), true)),
                Tie::Copy => {}
            }
        }
    }
    all.into_iter().map(|(name, _)| name).chain(set).collect()
}

impl Changes {
    fn change(&mut self, expr: &Expr) {
        let reached = ties(expr).into_iter().filter(|(_, tie)| *tie != Tie::Copy);
        self.changed.extend(reached.map(|(name, tie)| (name, tie == Tie::Part)));
    }

    fn tie(&mut self, names: &Ties, from: &Ties) {
        for (name, how) in names {
            let from = if *how == Tie::Part { parts(from.clone()) } else { from.clone() };
            self.tied.entry(name.clone()).or_default().extend(from);
        }
    }

    fn call(&mut self, callee: &Expr, args: &[ExprOrSpread]) {
        let given: Vec<Ties> = args.iter().map(|a| ties(&a.expr)).collect();
        let mut around = vec![];
        if let Some((object, name)) = method(callee) {
            around = ties(object);
            // A date is set in place too.
            if CHANGES.contains(&name) || name.starts_with("set") {
                self.change(object);
            }
            let of =
                |all: [&str; 2]| matches!(uncast(object), Expr::Ident(o) if all.contains(&&*o.sym));
            if of(["Object", "Reflect"]) && (name == "assign" || name.starts_with("define")) {
                args.iter().take(1).for_each(|a| self.change(&a.expr));
            }
            if let ("reduce" | "reduceRight", [function, first, ..]) = (name, args) {
                // It is called with what it gave before, and then with each item.
                let gives = vec![ties(&first.expr), parts(around)];
                return self.gives(&function.expr, gives);
            }
        } else if let Expr::Ident(name) = uncast(callee) {
            self.calls.push((name.sym.to_string(), given.clone()));
        }
        // A function among the arguments is called with parts of the rest.
        let rest = parts(around.into_iter().chain(given.into_iter().flatten()).collect());
        for arg in args {
            self.gives(&arg.expr, vec![rest.clone()]);
        }
    }

    /// `function` is called with these. The last goes for all others.
    fn gives(&mut self, function: &Expr, given: Vec<Ties>) {
        if let Some(params) = parameters(function) {
            for (i, names) in params.iter().enumerate() {
                if let Some(from) = given.get(i).or(given.last()) {
                    self.tie(names, from);
                }
            }
        } else if let Expr::Ident(name) = uncast(function) {
            self.calls.push((name.sym.to_string(), given));
        }
    }

    fn assign(&mut self, target: &Expr) {
        match uncast(target) {
            Expr::Ident(name) => drop(self.set.insert(name.sym.to_string())),
            Expr::Member(member) => self.change(&member.obj),
            Expr::TsNonNull(e) => self.assign(&e.expr),
            _ => {}
        }
    }

    /// Names and fields in a pattern that is assigned to, and not declared.
    fn assign_pattern(&mut self, pattern: &Pat) {
        struct Fields<'a>(&'a mut Changes);
        impl Visit for Fields<'_> {
            fn visit_pat(&mut self, pattern: &Pat) {
                if let Pat::Expr(e) = pattern {
                    self.0.assign(e);
                }
                pattern.visit_children_with(self);
            }
            fn visit_expr(&mut self, _: &Expr) {}
        }
        self.set.extend(names_in(pattern));
        pattern.visit_with(&mut Fields(self));
    }
}

impl Visit for Changes {
    fn visit_var_decl(&mut self, decl: &VarDecl) {
        for one in &decl.decls {
            if decl.kind == VarDeclKind::Var {
                // It holds outside of its block too, where it can hide another.
                self.set.extend(names_in(&one.name));
            }
            let Some(value) = &one.init else { continue };
            if let (Pat::Ident(name), Some(params)) = (&one.name, parameters(value)) {
                self.functions.insert(name.id.sym.to_string(), params);
            }
            self.tie(&taken(&one.name), &ties(value));
        }
        decl.visit_children_with(self);
    }

    fn visit_fn_decl(&mut self, decl: &FnDecl) {
        let params = decl.function.params.iter().map(|p| taken(&p.pat)).collect();
        self.functions.insert(decl.ident.sym.to_string(), params);
        decl.visit_children_with(self);
    }

    fn visit_switch_case(&mut self, case: &SwitchCase) {
        // Its names hold in the other cases too, which are not a block of their own.
        for decl in case.cons.iter().filter_map(Stmt::as_decl) {
            match decl {
                Decl::Var(var) => self.set.extend(var.decls.iter().flat_map(|d| names_in(&d.name))),
                Decl::Fn(f) => drop(self.set.insert(f.ident.sym.to_string())),
                Decl::Class(c) => drop(self.set.insert(c.ident.sym.to_string())),
                _ => {}
            }
        }
        case.visit_children_with(self);
    }

    fn visit_catch_clause(&mut self, clause: &CatchClause) {
        self.set.extend(clause.param.iter().flat_map(names_in));
        clause.visit_children_with(self);
    }

    fn visit_for_of_stmt(&mut self, each: &ForOfStmt) {
        let items = parts(ties(&each.right));
        match &each.left {
            ForHead::VarDecl(decl) => {
                decl.decls.iter().for_each(|d| self.tie(&taken(&d.name), &items));
            }
            ForHead::Pat(pattern) => {
                self.assign_pattern(pattern);
                self.tie(&taken(pattern), &items);
            }
            ForHead::UsingDecl(_) => {}
        }
        each.visit_children_with(self);
    }

    fn visit_call_expr(&mut self, call: &CallExpr) {
        if let Callee::Expr(callee) = &call.callee {
            self.call(callee, &call.args);
        }
        call.visit_children_with(self);
    }

    fn visit_opt_call(&mut self, call: &OptCall) {
        self.call(&call.callee, &call.args);
        call.visit_children_with(self);
    }

    fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement) {
        // A component is called with its props.
        if let JSXElementName::Ident(name) = &element.name {
            let given = element.attrs.iter().flat_map(|attr| match attr {
                JSXAttrOrSpread::SpreadElement(e) => ties(&e.expr),
                JSXAttrOrSpread::JSXAttr(attr) => match &attr.value {
                    Some(JSXAttrValue::JSXExprContainer(JSXExprContainer {
                        expr: JSXExpr::Expr(e),
                        ..
                    })) => ties(e),
                    _ => vec![],
                },
            });
            // Its own names for them stand for all of one, and what is in `props` is a part of that.
            self.calls.push((name.sym.to_string(), vec![copies(given.collect())]));
        }
        element.visit_children_with(self);
    }

    fn visit_assign_expr(&mut self, assign: &AssignExpr) {
        match &assign.left {
            AssignTarget::Simple(target) => match target {
                SimpleAssignTarget::Ident(name) => {
                    self.set.insert(name.id.sym.to_string());
                    self.tie(&vec![(name.id.sym.to_string(), Tie::Same)], &ties(&assign.right));
                }
                SimpleAssignTarget::Member(member) => {
                    self.change(&member.obj);
                    // What is put into something can be changed by way of that.
                    let held = copies(ties(&assign.right));
                    for (name, _) in ties(&member.obj) {
                        self.tie(&vec![(name, Tie::Same)], &held);
                    }
                }
                SimpleAssignTarget::Paren(e) => self.assign(&e.expr),
                SimpleAssignTarget::TsAs(e) => self.assign(&e.expr),
                SimpleAssignTarget::TsNonNull(e) => self.assign(&e.expr),
                SimpleAssignTarget::TsSatisfies(e) => self.assign(&e.expr),
                SimpleAssignTarget::TsTypeAssertion(e) => self.assign(&e.expr),
                _ => {}
            },
            AssignTarget::Pat(pattern) => {
                let pattern: Pat = pattern.clone().into();
                self.assign_pattern(&pattern);
                self.tie(&taken(&pattern), &ties(&assign.right));
            }
        }
        assign.visit_children_with(self);
    }

    fn visit_update_expr(&mut self, update: &UpdateExpr) {
        self.assign(&update.arg);
        update.visit_children_with(self);
    }

    fn visit_unary_expr(&mut self, unary: &UnaryExpr) {
        if unary.op == UnaryOp::Delete {
            self.assign(&unary.arg);
        }
        unary.visit_children_with(self);
    }
}
