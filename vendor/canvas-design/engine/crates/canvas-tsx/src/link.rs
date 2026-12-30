//! Files of an app and of the packages it uses, as functions that a page calls to load them.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use swc_common::comments::SingleThreadedComments;
use swc_common::{BytePos, DUMMY_SP, GLOBALS, Globals, Mark, Span, Spanned, SyntaxContext};
use swc_ecma_ast::*;
use swc_ecma_transforms_base::fixer::fixer;
use swc_ecma_transforms_base::helpers::{HELPERS, Helpers, inject_helpers};
use swc_ecma_transforms_base::hygiene::hygiene;
use swc_ecma_transforms_base::resolver;
use swc_ecma_transforms_module::common_js::{Config, FeatureFlag, common_js};
use swc_ecma_transforms_module::path::Resolver;
use swc_ecma_transforms_react::{Options as JsxOptions, Runtime, react};
use swc_ecma_transforms_typescript::strip;
use swc_ecma_visit::{Visit, VisitMut, VisitMutWith, VisitWith};

use crate::compile::{CompileOptions, print, reporting};
use crate::diagnostic::{Diagnostic, Diagnostics, Severity, position};
use crate::parse::{Parsed, parse_any, range, split_bom, with_stack};

/// A file that is ready to be called.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Linked {
    /// The body of `function (module, exports, require, process) { … }`, to go into an ES module. What
    /// the file exports is in `module.exports` afterwards, with `__esModule` where it is an ES module.
    pub code: String,
    /// What it asks `require` for, each once, in the order of the code. A name that is worked out as
    /// the code runs is not here, so `require` has to say no to what it does not know.
    pub requires: Vec<Require>,
}

/// A module that a file asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Require {
    pub from: String,
    /// True when the file catches the error and goes on without it.
    pub optional: bool,
    pub line: usize,
    pub column: usize,
}

/// Turn a TypeScript or JavaScript file into the body of a function. Its name says how to read it.
/// It is linked for production, and what only runs elsewhere asks for nothing. Its elements get no
/// ids: they belong to the app and not to a design.
///
/// `new URL('./logo.png', import.meta.url)` asks for the file as `require('./logo.png').default`, so
/// the module of a file that is no code has its address there.
pub fn link(file: &str, source: &str) -> Result<Linked, Diagnostics> {
    with_stack(file, source, || {
        let (_, text) = split_bom(source);
        GLOBALS.set(&Globals::new(), || link_text(file, text))
    })
}

fn link_text(file: &str, text: &str) -> Result<Linked, Diagnostics> {
    let fail = |at, message: String| Diagnostic::new(Severity::Error, file, text, at, message);
    let comments = SingleThreadedComments::default();
    let Parsed { mut module, source_map, start } = parse_any(file, text, Some(&comments))?;
    let mut checks = Checks::default();
    module.visit_with(&mut checks);
    if let Some((span, message)) = checks.refused {
        return Err(Diagnostics(vec![fail(range(start, span), message.to_string())]));
    }
    // `#!/usr/bin/env node` can only be the first line of a file.
    module.shebang = None;
    let is_module = module.body.iter().any(|item| item.is_module_decl());
    let extension = file.rsplit_once('.').map_or("", |(_, e)| e);
    let typed = matches!(extension, "ts" | "tsx" | "mts" | "cts");

    let (unresolved, top_level) = (Mark::new(), Mark::new());
    let helpers = Helpers::new(false);
    let (program, reports) = reporting(|| {
        HELPERS.set(&helpers, || {
            let mut program = Program::Module(module).apply(resolver(unresolved, top_level, typed));
            let global = SyntaxContext::empty().apply_mark(unresolved);
            program.visit_mut_with(&mut Settle { global });
            if typed {
                program = program.apply(strip(unresolved, top_level));
            }
            let jsx = JsxOptions {
                runtime: Some(Runtime::Automatic),
                throw_if_namespace: Some(false),
                ..Default::default()
            };
            program = program.apply(react(
                source_map.clone(),
                Some(&comments),
                jsx,
                None,
                top_level,
                unresolved,
            ));
            // Anything else is the body of such a function already.
            if is_module || checks.imports {
                let config = Config {
                    preserve_import_meta: true,
                    allow_top_level_this: !is_module,
                    ..Default::default()
                };
                let flags = FeatureFlag { support_block_scoping: true, support_arrow: true };
                program = program
                    .apply(common_js(Resolver::Default, unresolved, config, flags))
                    .apply(inject_helpers(unresolved));
            }
            program
        })
    });
    let errors: Vec<_> = reports
        .into_iter()
        .filter(|(severity, ..)| *severity == Severity::Error)
        .map(|(_, span, message)| fail(span.map_or(0..0, |s| range(start, s)), message))
        .collect();
    if !errors.is_empty() {
        return Err(Diagnostics(errors));
    }

    let mut asks = Asks {
        text,
        start,
        global: SyntaxContext::empty().apply_mark(unresolved),
        caught: false,
        found: vec![],
    };
    program.visit_with(&mut asks);
    let requires = asks.found;

    let program = program.apply(hygiene()).apply(fixer(None));
    let options = CompileOptions { ids: false, source_map: false, minify: false };
    let (code, _) = print(file, &program, &source_map, &options);
    // In a block of its own, a file may call something `process` or `module` too.
    Ok(Linked { code: format!("{{\n{code}\n}}"), requires })
}

/// Writes in what a build would: `process.env.NODE_ENV`, `import.meta.env` and the files that
/// `import.meta.url` leads to.
struct Settle {
    global: SyntaxContext,
}

/// What `import.meta.env` has in a production build.
const ENV: [(&str, Result<&str, bool>); 5] = [
    ("MODE", Ok("production")),
    ("BASE_URL", Ok("/")),
    ("PROD", Err(true)),
    ("DEV", Err(false)),
    ("SSR", Err(false)),
];

fn constant(value: Result<&str, bool>) -> Box<Expr> {
    Box::new(Expr::Lit(match value {
        Ok(text) => Lit::Str(text.into()),
        Err(on) => Lit::Bool(on.into()),
    }))
}

fn is_meta(expr: &Expr) -> bool {
    matches!(expr, Expr::MetaProp(m) if m.kind == MetaPropKind::ImportMeta)
}

fn member<'a>(expr: &'a Expr, name: &str) -> Option<&'a Expr> {
    let Expr::Member(MemberExpr { obj, prop, .. }) = expr else { return None };
    let is = match prop {
        MemberProp::Ident(i) => i.sym == *name,
        MemberProp::Computed(c) => matches!(&*c.expr, Expr::Lit(Lit::Str(s)) if s.value == *name),
        MemberProp::PrivateName(_) => false,
    };
    is.then_some(obj)
}

impl VisitMut for Settle {
    fn visit_mut_expr(&mut self, expr: &mut Expr) {
        let env = member(expr, "NODE_ENV").and_then(|env| member(env, "env"));
        if matches!(env, Some(Expr::Ident(i)) if i.sym == *"process" && i.ctxt == self.global) {
            *expr = Expr::Lit(Lit::Str("production".into()));
            return;
        }
        for (name, value) in ENV {
            if member(expr, name).and_then(|env| member(env, "env")).is_some_and(is_meta) {
                *expr = *constant(value);
                return;
            }
        }
        if member(expr, "env").is_some_and(is_meta) {
            let pair = |(name, value): (&str, _)| {
                PropOrSpread::Prop(Box::new(Prop::KeyValue(KeyValueProp {
                    key: PropName::Ident(IdentName::new(name.into(), DUMMY_SP)),
                    value: constant(value),
                })))
            };
            let props = ENV.into_iter().map(pair).collect();
            *expr = Expr::Object(ObjectLit { span: DUMMY_SP, props });
            return;
        }
        if let Expr::New(NewExpr { callee, args: Some(args), .. }) = expr
            && matches!(&**callee, Expr::Ident(i) if i.sym == *"URL" && i.ctxt == self.global)
            && let [file, base] = &mut args[..]
            && member(&base.expr, "url").is_some_and(is_meta)
            && text_of(&file.expr).is_some_and(|f| f.starts_with('.') && !is_code(&f))
        {
            let name = std::mem::replace(&mut file.expr, Expr::undefined(DUMMY_SP));
            let require = Ident::new("require".into(), DUMMY_SP, self.global);
            *file.expr = Expr::Member(MemberExpr {
                span: DUMMY_SP,
                obj: Box::new(Expr::Call(CallExpr {
                    callee: Callee::Expr(Box::new(Expr::Ident(require))),
                    args: vec![ExprOrSpread { spread: None, expr: name }],
                    ..Default::default()
                })),
                prop: MemberProp::Ident(IdentName::new("default".into(), DUMMY_SP)),
            });
            args.pop();
            return;
        }
        expr.visit_mut_children_with(self);
    }
}

/// A string that is written out, in quotes or as a template.
fn text_of(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(Lit::Str(s)) => Some(s.value.to_string_lossy().into_owned()),
        Expr::Tpl(Tpl { exprs, quasis, .. }) if exprs.is_empty() => {
            Some(quasis.first()?.cooked.as_ref()?.to_string_lossy().into_owned())
        }
        _ => None,
    }
}

fn is_code(file: &str) -> bool {
    let extension = file.rsplit_once('.').map_or("", |(_, e)| e);
    matches!(extension, "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")
}

/// What cannot be in the function that a file becomes, also where it never runs: the page could not
/// read any of the design then.
#[derive(Default)]
struct Checks {
    /// Inside a function of the file.
    inside: bool,
    refused: Option<(Span, &'static str)>,
    /// Whether it has `import(…)`.
    imports: bool,
}

impl Checks {
    fn waits(&mut self, span: Span) {
        if !self.inside {
            let message = "A design cannot use a file that waits with `await` outside a function.";
            self.refused.get_or_insert((span, message));
        }
    }

    fn within(&mut self, visit: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.inside, true);
        visit(self);
        self.inside = before;
    }
}

impl Visit for Checks {
    fn visit_function(&mut self, f: &Function) {
        let mut names = HashSet::new();
        for param in &f.params {
            if let Pat::Ident(name) = &param.pat
                && !names.insert(&name.sym)
            {
                let message = "Two parameters of this function have the same name.";
                self.refused.get_or_insert((name.span, message));
            }
        }
        self.within(|checks| f.visit_children_with(checks));
    }

    fn visit_arrow_expr(&mut self, f: &ArrowExpr) {
        self.within(|checks| f.visit_children_with(checks));
    }

    fn visit_await_expr(&mut self, wait: &AwaitExpr) {
        self.waits(wait.span);
        wait.visit_children_with(self);
    }

    fn visit_for_of_stmt(&mut self, each: &ForOfStmt) {
        if each.is_await {
            self.waits(each.span);
        }
        each.visit_children_with(self);
    }

    fn visit_with_stmt(&mut self, with: &WithStmt) {
        self.refused.get_or_insert((with.span, "A design cannot use code that has `with` in it."));
    }

    fn visit_decorator(&mut self, decorator: &Decorator) {
        let message = "A design cannot use code that has decorators in it.";
        self.refused.get_or_insert((decorator.span, message));
    }

    fn visit_import(&mut self, _: &Import) {
        self.imports = true;
    }
}

/// Finds the calls of `require` that can run.
struct Asks<'a> {
    text: &'a str,
    start: BytePos,
    global: SyntaxContext,
    /// Where an error is caught.
    caught: bool,
    found: Vec<Require>,
}

impl Asks<'_> {
    fn add(&mut self, from: String, span: Span) {
        if let Some(known) = self.found.iter_mut().find(|r| r.from == from) {
            known.optional &= self.caught;
            return;
        }
        let at = if span.is_dummy() { 0 } else { range(self.start, span).start };
        let (line, column) = position(self.text, at);
        self.found.push(Require { from, optional: self.caught, line, column });
    }
}

/// What a condition comes to, where it is plain once `NODE_ENV` is written in.
fn settled(test: &Expr) -> Option<bool> {
    match test {
        Expr::Paren(p) => settled(&p.expr),
        Expr::Lit(Lit::Bool(b)) => Some(b.value),
        Expr::Unary(UnaryExpr { op: UnaryOp::Bang, arg, .. }) => settled(arg).map(|b| !b),
        Expr::Bin(BinExpr { op, left, right, .. }) => match op {
            BinaryOp::LogicalAnd => match (settled(left), settled(right)) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            },
            BinaryOp::LogicalOr => match (settled(left), settled(right)) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            },
            BinaryOp::EqEq | BinaryOp::EqEqEq | BinaryOp::NotEq | BinaryOp::NotEqEq => {
                let (Expr::Lit(Lit::Str(a)), Expr::Lit(Lit::Str(b))) = (&**left, &**right) else {
                    return None;
                };
                let same = a.value == b.value;
                Some(if matches!(op, BinaryOp::EqEq | BinaryOp::EqEqEq) { same } else { !same })
            }
            _ => None,
        },
        _ => None,
    }
}

impl Visit for Asks<'_> {
    fn visit_call_expr(&mut self, call: &CallExpr) {
        let Callee::Expr(callee) = &call.callee else { return call.visit_children_with(self) };
        if matches!(&**callee, Expr::Ident(i) if i.sym == *"require" && i.ctxt == self.global)
            && let [ExprOrSpread { spread: None, expr }] = &*call.args
            && let Some(from) = text_of(expr)
        {
            let span = if expr.span().is_dummy() { call.span } else { expr.span() };
            self.add(from, span);
        }
        // `import('./x').catch(…)`, and `then` with something to do when it fails.
        let catches = |m: &MemberProp| match m {
            MemberProp::Ident(i) if i.sym == *"catch" => !call.args.is_empty(),
            MemberProp::Ident(i) if i.sym == *"then" => call.args.len() > 1,
            _ => false,
        };
        let before = self.caught;
        self.caught |= matches!(&**callee, Expr::Member(m) if catches(&m.prop));
        callee.visit_with(self);
        self.caught = before;
        call.args.visit_with(self);
    }

    fn visit_if_stmt(&mut self, branch: &IfStmt) {
        let test = settled(&branch.test);
        branch.test.visit_with(self);
        if test != Some(false) {
            branch.cons.visit_with(self);
        }
        if test != Some(true) {
            branch.alt.visit_with(self);
        }
    }

    fn visit_cond_expr(&mut self, cond: &CondExpr) {
        let test = settled(&cond.test);
        cond.test.visit_with(self);
        if test != Some(false) {
            cond.cons.visit_with(self);
        }
        if test != Some(true) {
            cond.alt.visit_with(self);
        }
    }

    fn visit_bin_expr(&mut self, bin: &BinExpr) {
        bin.left.visit_with(self);
        let skips = match bin.op {
            BinaryOp::LogicalAnd => settled(&bin.left) == Some(false),
            BinaryOp::LogicalOr => settled(&bin.left) == Some(true),
            _ => false,
        };
        if !skips {
            bin.right.visit_with(self);
        }
    }

    fn visit_try_stmt(&mut self, block: &TryStmt) {
        let before = self.caught;
        self.caught |= block.handler.is_some();
        block.block.visit_with(self);
        self.caught = before;
        block.handler.visit_with(self);
        block.finalizer.visit_with(self);
    }
}
