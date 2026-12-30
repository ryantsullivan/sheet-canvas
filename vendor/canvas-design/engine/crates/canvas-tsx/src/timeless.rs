//! Finds what makes a frame of an animated scene depend on something besides its time.

use std::collections::HashMap;

use swc_common::{Globals, Mark, Span, Spanned};
use swc_ecma_ast::{
    CallExpr, Callee, ExportAll, Expr, Id, Ident, ImportDecl, JSXAttr, JSXAttrName,
    JSXAttrOrSpread, JSXAttrValue, JSXElementName, JSXExpr, JSXOpeningElement, Lit, MemberExpr,
    MemberProp, NamedExport, NewExpr, ObjectPat, ObjectPatProp, OptChainBase, Pass, Pat, Program,
    PropName, Str, TsExprWithTypeArgs, TsType, VarDeclarator,
};
use swc_ecma_transforms_base::resolver;
use swc_ecma_visit::{Visit, VisitWith};

use crate::diagnostic::{Diagnostic, Diagnostics, Severity};
use crate::parse::{parse, split_bom, with_stack};

const RANDOM: &str = "Random numbers change with every render. Use `random(seed)` from `@motion`.";
const CLOCK: &str = "A scene has no clock but its own. Use `useTime()` from `@motion`.";
const TIMER: &str =
    "Nothing can wait in a scene, since a frame is drawn at once. Work it out from `useTime()`.";
const NETWORK: &str = "A scene cannot reach the network. Keep what it shows in the project.";

/// The places where the code of a scene reads the clock, random numbers or the network, or starts a
/// timer, in the order they appear. A name that the code gives to something of its own is fine.
pub fn timeless(file: &str, source: &str) -> Result<Vec<Diagnostic>, Diagnostics> {
    with_stack(file, source, || find(file, split_bom(source).1))
}

fn find(file: &str, text: &str) -> Result<Vec<Diagnostic>, Diagnostics> {
    let parsed = parse(file, text)?;
    let mut found = Vec::new();
    swc_common::GLOBALS.set(&Globals::new(), || {
        let (unresolved, top_level) = (Mark::new(), Mark::new());
        let mut program = Program::Module(parsed.module.clone());
        resolver(unresolved, top_level, true).process(&mut program);
        let mut walk = Walk { unresolved, names: HashMap::new(), found: &mut found };
        // The first time finds the other names that the code gives to what every page has, which
        // can be further down than where they are used.
        program.visit_with(&mut walk);
        walk.found.clear();
        program.visit_with(&mut walk);
    });
    found.sort_by_key(|(span, _)| span.lo);
    let warning = |(span, message)| {
        Diagnostic::new(Severity::Warning, file, text, parsed.range(span), message)
    };
    Ok(found.into_iter().map(warning).collect())
}

struct Walk<'a> {
    unresolved: Mark,
    /// What `const { Math: M } = window` and `const M = Math` call it.
    names: HashMap<Id, &'static str>,
    found: &'a mut Vec<(Span, &'static str)>,
}

impl Walk<'_> {
    /// The name of something that every page has: `Date`, `window.Date` or `globalThis['Date']`.
    fn global<'e>(&self, expr: &'e Expr) -> Option<&'e str> {
        match plain(expr) {
            Expr::Ident(ident) if self.is_free(ident) => Some(&*ident.sym),
            Expr::Ident(ident) => self.names.get(&ident.to_id()).copied(),
            Expr::Member(member) => self.of_window(member),
            Expr::OptChain(chain) => match &*chain.base {
                OptChainBase::Member(member) => self.of_window(member),
                OptChainBase::Call(_) => None,
            },
            _ => None,
        }
    }

    fn is_free(&self, ident: &Ident) -> bool {
        ident.ctxt.outer() == self.unresolved
    }

    fn of_window<'e>(&self, member: &'e MemberExpr) -> Option<&'e str> {
        match self.global(&member.obj)? {
            "window" | "globalThis" | "self" => property(member),
            _ => None,
        }
    }

    fn note(&mut self, span: Span, message: &'static str) {
        self.found.push((span, message));
    }

    fn name(&mut self, span: Span, name: &str) {
        match name {
            "setTimeout"
            | "setInterval"
            | "setImmediate"
            | "requestAnimationFrame"
            | "requestIdleCallback" => self.note(span, TIMER),
            "fetch" | "XMLHttpRequest" | "WebSocket" | "EventSource" => self.note(span, NETWORK),
            _ => {}
        }
    }

    /// `of.name`, or `name` taken out of `of`.
    fn part(&mut self, span: Span, of: &str, name: &str) {
        match (of, name) {
            ("Math", "random") | ("crypto", "randomUUID" | "getRandomValues") => {
                self.note(span, RANDOM);
            }
            ("Date" | "performance", "now") => self.note(span, CLOCK),
            _ => {}
        }
    }

    /// Remember that the code calls something that every page has by a name of its own.
    fn call(&mut self, own: &Ident, name: &str) {
        let known = ["window", "globalThis", "self", "Math", "Date", "performance", "crypto"];
        if let Some(name) = known.into_iter().find(|known| *known == name) {
            self.names.insert(own.to_id(), name);
        }
    }

    /// `const { random } = Math`, and `const { Math: { random } } = window`.
    fn taken(&mut self, pattern: &ObjectPat, of: &str) {
        let window = matches!(of, "window" | "globalThis" | "self");
        for prop in &pattern.props {
            let (name, own, inner) = match prop {
                ObjectPatProp::Assign(one) => (&*one.key.sym, Some(&one.key.id), None),
                ObjectPatProp::KeyValue(pair) => match (&pair.key, &*pair.value) {
                    (PropName::Ident(name), Pat::Ident(own)) => (&*name.sym, Some(&own.id), None),
                    (PropName::Ident(name), Pat::Object(inner)) => (&*name.sym, None, Some(inner)),
                    (PropName::Ident(name), _) => (&*name.sym, None, None),
                    _ => continue,
                },
                ObjectPatProp::Rest(_) => continue,
            };
            if !window {
                self.part(prop.span(), of, name);
            } else if let Some(inner) = inner {
                self.taken(inner, name);
            } else {
                self.name(prop.span(), name);
                if let Some(own) = own {
                    self.call(own, name);
                }
            }
        }
    }

    fn module(&mut self, from: &Str) {
        self.address(from.span, from.value.as_str().unwrap_or_default());
    }

    fn loads(&mut self, attr: &JSXAttr) {
        let name = match &attr.name {
            JSXAttrName::Ident(name) => &*name.sym,
            JSXAttrName::JSXNamespacedName(name) => &*name.name.sym,
        };
        if !matches!(name, "src" | "href" | "xlinkHref" | "poster") {
            return;
        }
        let text = match &attr.value {
            Some(JSXAttrValue::Str(text)) => text.value.as_str(),
            Some(JSXAttrValue::JSXExprContainer(inside)) => match &inside.expr {
                JSXExpr::Expr(expr) => start(expr),
                JSXExpr::JSXEmptyExpr(_) => None,
            },
            _ => None,
        };
        self.address(attr.span, text.unwrap_or_default());
    }

    fn address(&mut self, span: Span, text: &str) {
        let text = text.trim_start().to_ascii_lowercase();
        if ["http://", "https://", "//"].iter().any(|start| text.starts_with(start)) {
            self.note(span, NETWORK);
        }
    }
}

impl Visit for Walk<'_> {
    fn visit_var_declarator(&mut self, one: &VarDeclarator) {
        if let Some(of) = one.init.as_deref().and_then(|init| self.global(init)) {
            match &one.name {
                Pat::Object(pattern) => self.taken(pattern, of),
                Pat::Ident(own) => self.call(&own.id, of),
                _ => {}
            }
        }
        one.visit_children_with(self);
    }

    // Types are gone before a scene runs.
    fn visit_ts_type(&mut self, _: &TsType) {}

    fn visit_ts_expr_with_type_args(&mut self, _: &TsExprWithTypeArgs) {}

    fn visit_import_decl(&mut self, import: &ImportDecl) {
        self.module(&import.src);
    }

    fn visit_export_all(&mut self, export: &ExportAll) {
        self.module(&export.src);
    }

    fn visit_named_export(&mut self, export: &NamedExport) {
        if let Some(from) = &export.src {
            self.module(from);
        }
    }

    fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement) {
        // A link loads nothing until someone follows it.
        let link = matches!(&element.name, JSXElementName::Ident(name) if &*name.sym == "a");
        for attr in &element.attrs {
            if let JSXAttrOrSpread::JSXAttr(attr) = attr
                && !link
            {
                self.loads(attr);
            }
        }
        element.visit_children_with(self);
    }

    fn visit_ident(&mut self, ident: &Ident) {
        if self.is_free(ident) {
            self.name(ident.span, &ident.sym);
        }
    }

    fn visit_member_expr(&mut self, member: &MemberExpr) {
        if let Some(name) = self.of_window(member) {
            self.name(member.span, name);
        }
        if let (Some(of), Some(name)) = (self.global(&member.obj), property(member)) {
            self.part(member.span, of, name);
        }
        member.visit_children_with(self);
    }

    fn visit_new_expr(&mut self, new: &NewExpr) {
        // With a moment given, a date is a value like any other.
        let given = new.args.as_ref().is_some_and(|args| !args.is_empty());
        if !given && self.global(&new.callee) == Some("Date") {
            self.note(new.span, CLOCK);
        }
        new.visit_children_with(self);
    }

    fn visit_call_expr(&mut self, call: &CallExpr) {
        if let (Callee::Import(_), Some(from)) = (&call.callee, call.args.first()) {
            self.address(call.span, start(&from.expr).unwrap_or_default());
        }
        // Without `new`, a date is the time now, whatever it is given.
        if let Callee::Expr(callee) = &call.callee
            && self.global(callee) == Some("Date")
        {
            self.note(call.span, CLOCK);
        }
        call.visit_children_with(self);
    }
}

/// An expression without the brackets and the types around it.
fn plain(expr: &Expr) -> &Expr {
    match expr {
        Expr::Paren(inner) => plain(&inner.expr),
        Expr::TsAs(inner) => plain(&inner.expr),
        Expr::TsNonNull(inner) => plain(&inner.expr),
        _ => expr,
    }
}

/// The property that is read, when the code says it as it is.
fn property(member: &MemberExpr) -> Option<&str> {
    match &member.prop {
        MemberProp::Ident(name) => Some(&*name.sym),
        MemberProp::Computed(computed) => match plain(&computed.expr) {
            Expr::Lit(Lit::Str(text)) => text.value.as_str(),
            _ => None,
        },
        MemberProp::PrivateName(_) => None,
    }
}

/// The text that an expression starts with, when the code says it as it is.
fn start(expr: &Expr) -> Option<&str> {
    match plain(expr) {
        Expr::Lit(Lit::Str(text)) => text.value.as_str(),
        Expr::Tpl(text) => text.quasis.first().map(|first| &*first.raw),
        Expr::Bin(sum) => start(&sum.left),
        _ => None,
    }
}
