//! The React components a file exports, for a canvas that shows Claude what an app already has.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use swc_common::{BytePos, Span, Spanned};
use swc_ecma_ast::*;
use swc_ecma_visit::{Visit, VisitWith};

use crate::diagnostic::{Diagnostics, position};
use crate::parse::{Parsed, parse_any, range, split_bom, with_stack};
use crate::tree::{key_name, uncast};

/// A component that other files can import.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Component {
    /// What the file calls it. A default export without a name has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The name to import: `default` for the default export.
    pub export: String,
    pub line: usize,
    /// What the comment above it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// The props whose types are written in this file.
    pub props: Vec<Prop>,
    /// True when it takes more than `props` says, such as those of a type from another file.
    pub more: bool,
}

/// One prop of a component.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prop {
    pub name: String,
    /// Its type as written, shortened when it is long.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub optional: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

/// List the components a TypeScript or JavaScript file exports: what has a name with a capital and is
/// a function or a class that draws something, or is made by a call such as `forwardRef` or `styled`.
pub fn components(file: &str, source: &str) -> Result<Vec<Component>, Diagnostics> {
    with_stack(file, source, || {
        let (_, text) = split_bom(source);
        let Parsed { module, start, .. } = parse_any(file, text, None)?;
        let mut reader = Reader { text, start, made: HashMap::new(), types: HashMap::new() };
        reader.learn(&module);
        Ok(reader.exports(&module))
    })
}

/// Something at the top of the file that has a name.
#[derive(Clone, Copy)]
struct Made<'a> {
    /// The whole statement, which a comment stands above.
    statement: Span,
    /// What it is made of. None for what is no function, class or value.
    from: From<'a>,
}

#[derive(Clone, Copy)]
enum From<'a> {
    Function(&'a Function),
    Class(&'a Class),
    Value(&'a Expr, Option<&'a TsType>),
}

struct Reader<'a> {
    text: &'a str,
    start: BytePos,
    made: HashMap<&'a str, Made<'a>>,
    types: HashMap<&'a str, Type<'a>>,
}

#[derive(Clone, Copy)]
enum Type<'a> {
    Interface(&'a TsInterfaceDecl),
    Alias(&'a TsType),
}

/// How far types and values are followed. Code can name itself.
const MOST_STEPS: usize = 8;
/// The longest type that is shown in full.
const MOST_TYPE: usize = 120;

impl<'a> Reader<'a> {
    fn learn(&mut self, module: &'a Module) {
        for item in &module.body {
            let decl = match item {
                ModuleItem::Stmt(Stmt::Decl(decl)) => decl,
                ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(export)) => &export.decl,
                _ => continue,
            };
            let statement = item.span();
            match decl {
                Decl::Fn(f) => {
                    let from = From::Function(&f.function);
                    self.made.insert(&f.ident.sym, Made { statement, from });
                }
                Decl::Class(c) => {
                    self.made.insert(&c.ident.sym, Made { statement, from: From::Class(&c.class) });
                }
                Decl::Var(var) => {
                    for d in &var.decls {
                        let (Pat::Ident(name), Some(init)) = (&d.name, &d.init) else { continue };
                        let given = name.type_ann.as_ref().map(|t| &*t.type_ann);
                        let from = From::Value(init, given);
                        self.made.insert(&name.id.sym, Made { statement, from });
                    }
                }
                Decl::TsInterface(i) => {
                    self.types.insert(&i.id.sym, Type::Interface(i));
                }
                Decl::TsTypeAlias(t) => {
                    self.types.insert(&t.id.sym, Type::Alias(&t.type_ann));
                }
                _ => {}
            }
        }
    }

    fn exports(&self, module: &'a Module) -> Vec<Component> {
        let mut found = vec![];
        let mut add = |local: Option<&str>, export: &str, made: Made<'a>| {
            // What a small letter starts cannot be used as a tag.
            if export != "default" && !export.starts_with(|c: char| c.is_uppercase()) {
                return;
            }
            if let Some((props, more)) = self.component(made.from, 0) {
                found.push(Component {
                    name: local.map(str::to_string),
                    export: export.to_string(),
                    line: self.line(made.statement),
                    about: self.about(made.statement),
                    props,
                    more,
                });
            }
        };
        for item in &module.body {
            let ModuleItem::ModuleDecl(decl) = item else { continue };
            let statement = item.span();
            match decl {
                ModuleDecl::ExportDecl(export) => match &export.decl {
                    // Overloads have no body.
                    Decl::Fn(f) if f.function.body.is_none() => {}
                    Decl::Fn(f) => add(Some(&f.ident.sym), &f.ident.sym, self.made[&*f.ident.sym]),
                    Decl::Class(c) => {
                        add(Some(&c.ident.sym), &c.ident.sym, self.made[&*c.ident.sym]);
                    }
                    Decl::Var(var) => {
                        for d in &var.decls {
                            if let Pat::Ident(name) = &d.name
                                && let Some(made) = self.made.get(&*name.id.sym)
                            {
                                add(Some(&name.id.sym), &name.id.sym, *made);
                            }
                        }
                    }
                    _ => {}
                },
                ModuleDecl::ExportNamed(NamedExport {
                    specifiers,
                    src: None,
                    type_only: false,
                    ..
                }) => {
                    for specifier in specifiers {
                        let ExportSpecifier::Named(n) = specifier else { continue };
                        let ModuleExportName::Ident(local) = &n.orig else { continue };
                        let export = match &n.exported {
                            Some(ModuleExportName::Ident(name)) => &*name.sym,
                            Some(ModuleExportName::Str(_)) => continue,
                            None => &*local.sym,
                        };
                        if let Some(made) = self.made.get(&*local.sym) {
                            add(Some(&local.sym), export, *made);
                        }
                    }
                }
                ModuleDecl::ExportDefaultDecl(export) => match &export.decl {
                    DefaultDecl::Fn(f) => {
                        let from = From::Function(&f.function);
                        add(f.ident.as_ref().map(|i| &*i.sym), "default", Made { statement, from });
                    }
                    DefaultDecl::Class(c) => {
                        let from = From::Class(&c.class);
                        add(c.ident.as_ref().map(|i| &*i.sym), "default", Made { statement, from });
                    }
                    DefaultDecl::TsInterfaceDecl(_) => {}
                },
                ModuleDecl::ExportDefaultExpr(export) => {
                    // `export default memo(Card)` is still Card.
                    let inner = innermost(&export.expr);
                    let name = match inner {
                        Expr::Ident(i) => Some(&*i.sym),
                        Expr::Fn(f) => f.ident.as_ref().map(|i| &*i.sym),
                        _ => None,
                    };
                    let made = match inner {
                        Expr::Ident(i) => self.made.get(&*i.sym).copied(),
                        _ => None,
                    };
                    let from = From::Value(&export.expr, None);
                    add(name, "default", made.unwrap_or(Made { statement, from }));
                }
                _ => {}
            }
        }
        found
    }

    fn line(&self, span: Span) -> usize {
        position(self.text, range(self.start, span).start).0
    }

    /// The first paragraph of the `/** … */` right above.
    fn about(&self, span: Span) -> Option<String> {
        let above = self.text[..range(self.start, span).start].trim_end().strip_suffix("*/")?;
        let (_, comment) = above.rsplit_once("/**")?;
        if comment.contains("*/") {
            return None;
        }
        let words: Vec<_> = comment
            .lines()
            .map(|line| line.trim().trim_start_matches('*').trim())
            .skip_while(|line| line.is_empty())
            .take_while(|line| !line.is_empty() && !line.starts_with('@'))
            .collect();
        Some(words.join(" ")).filter(|w| !w.is_empty())
    }

    /// The props of what may be a component, and whether it takes more. None when it is not one.
    fn component(&self, from: From<'a>, steps: usize) -> Option<(Vec<Prop>, bool)> {
        if steps > MOST_STEPS {
            return None;
        }
        match from {
            From::Function(f) => draws(f).then(|| self.taken(f.params.first().map(|p| &p.pat))),
            From::Class(class) => {
                let parent = class.super_class.as_deref()?;
                let name = match parent {
                    Expr::Ident(i) => &i.sym,
                    Expr::Member(MemberExpr { prop: MemberProp::Ident(i), .. }) => &i.sym,
                    _ => return None,
                };
                let props = class.super_type_params.as_ref().and_then(|t| t.params.first());
                matches!(&**name, "Component" | "PureComponent").then(|| self.given(props))
            }
            From::Value(expr, given) => {
                // `const Card: FC<CardProps> = …`
                let stated = given.and_then(|t| match t {
                    TsType::TsTypeRef(r) => r.type_params.as_ref()?.params.first(),
                    _ => None,
                });
                let found = self.value(uncast(expr), steps)?;
                Some(if stated.is_some() { self.given(stated) } else { found })
            }
        }
    }

    fn value(&self, expr: &'a Expr, steps: usize) -> Option<(Vec<Prop>, bool)> {
        match expr {
            Expr::Arrow(f) => draws(f).then(|| self.taken(f.params.first())),
            Expr::Fn(f) => self.component(From::Function(&f.function), steps + 1),
            Expr::Class(c) => self.component(From::Class(&c.class), steps + 1),
            Expr::Ident(i) => self.component(self.made.get(&*i.sym)?.from, steps + 1),
            // styled.div`…` and styled(Button)`…`
            Expr::TaggedTpl(t) => t.tag.is_styled().then(|| (vec![], true)),
            Expr::Call(call) => {
                let Callee::Expr(callee) = &call.callee else { return None };
                if callee.is_styled() {
                    return Some((vec![], true));
                }
                let name = match &**callee {
                    Expr::Ident(i) => &*i.sym,
                    Expr::Member(MemberExpr { prop: MemberProp::Ident(i), .. }) => &*i.sym,
                    // connect(…)(Card)
                    Expr::Call(_) => "",
                    _ => return None,
                };
                let types = call.type_args.as_ref().map(|t| &*t.params);
                let stated = match name {
                    "forwardRef" => types.and_then(|t| t.get(1)),
                    "memo" => types.and_then(|t| t.first()),
                    "lazy" | "dynamic" | "loadable" => return Some((vec![], true)),
                    _ => None,
                };
                let inner = call.args.first().and_then(|a| match uncast(&a.expr) {
                    // `memo(Card)` of a Card that comes from another file.
                    Expr::Ident(i)
                        if i.sym.starts_with(|c: char| c.is_uppercase())
                            && !self.made.contains_key(&*i.sym) =>
                    {
                        Some((vec![], true))
                    }
                    other => self.value(other, steps + 1),
                });
                match stated {
                    Some(_) => Some(self.given(stated)),
                    None => inner,
                }
            }
            _ => None,
        }
    }

    /// The props of a component by its first parameter.
    fn taken(&self, first: Option<&'a Pat>) -> (Vec<Prop>, bool) {
        let Some(first) = first else { return (vec![], false) };
        let first = match first {
            Pat::Assign(a) => &*a.left,
            other => other,
        };
        let (annotation, object) = match first {
            Pat::Ident(i) => (&i.type_ann, None),
            Pat::Object(o) => (&o.type_ann, Some(o)),
            _ => return (vec![], true),
        };
        if let Some(annotation) = annotation {
            return self.given(Some(&annotation.type_ann));
        }
        // JavaScript: what it takes apart is all there is to go by.
        let mut props = vec![];
        let mut more = object.is_none();
        for prop in object.iter().flat_map(|o| &o.props) {
            let (name, optional) = match prop {
                ObjectPatProp::KeyValue(kv) => match key_name(&kv.key) {
                    Some(name) => (name, matches!(&*kv.value, Pat::Assign(_))),
                    None => {
                        more = true;
                        continue;
                    }
                },
                ObjectPatProp::Assign(a) => (a.key.id.sym.to_string(), a.value.is_some()),
                ObjectPatProp::Rest(_) => {
                    more = true;
                    continue;
                }
            };
            props.push(Prop { name, kind: None, optional, about: None });
        }
        (props, more)
    }

    fn given(&self, props: Option<&'a (impl AsRef<TsType> + ?Sized)>) -> (Vec<Prop>, bool) {
        let mut found = (vec![], false);
        match props {
            Some(props) => self.gather(props.as_ref(), &mut found, 0),
            None => found.1 = true,
        }
        found
    }

    fn gather(&self, props: &'a TsType, found: &mut (Vec<Prop>, bool), steps: usize) {
        if steps > MOST_STEPS {
            found.1 = true;
            return;
        }
        match props {
            TsType::TsTypeLit(lit) => self.members(&lit.members, found),
            TsType::TsParenthesizedType(p) => self.gather(&p.type_ann, found, steps + 1),
            TsType::TsUnionOrIntersectionType(TsUnionOrIntersectionType::TsIntersectionType(i)) => {
                for part in &i.types {
                    self.gather(part, found, steps + 1);
                }
            }
            TsType::TsTypeRef(TsTypeRef { type_name, type_params, .. }) => {
                let params = type_params.as_ref().map_or(&[][..], |p| &p.params);
                match type_name {
                    TsEntityName::Ident(name) => self.named(&name.sym, params, found, steps),
                    // React.PropsWithChildren
                    TsEntityName::TsQualifiedName(q) => {
                        self.wrapped(&q.right.sym, params, found, steps);
                    }
                }
            }
            _ => found.1 = true,
        }
    }

    fn named(
        &self,
        name: &str,
        params: &'a [Box<TsType>],
        found: &mut (Vec<Prop>, bool),
        steps: usize,
    ) {
        if steps > MOST_STEPS {
            found.1 = true;
            return;
        }
        match self.types.get(name) {
            Some(Type::Alias(alias)) => self.gather(alias, found, steps + 1),
            Some(Type::Interface(i)) => {
                self.members(&i.body.body, found);
                for parent in &i.extends {
                    let params = parent.type_args.as_ref().map_or(&[][..], |p| &p.params);
                    match &*parent.expr {
                        Expr::Ident(p) => self.named(&p.sym, params, found, steps + 1),
                        Expr::Member(MemberExpr { prop: MemberProp::Ident(p), .. }) => {
                            self.wrapped(&p.sym, params, found, steps + 1);
                        }
                        _ => found.1 = true,
                    }
                }
            }
            None => self.wrapped(name, params, found, steps),
        }
    }

    /// `PropsWithChildren<CardProps>` and `Readonly<CardProps>`.
    fn wrapped(
        &self,
        name: &str,
        params: &'a [Box<TsType>],
        found: &mut (Vec<Prop>, bool),
        steps: usize,
    ) {
        if !matches!(name, "PropsWithChildren" | "Readonly") {
            found.1 = true;
            return;
        }
        if let Some(inner) = params.first() {
            self.gather(inner, found, steps + 1);
        }
        if name == "PropsWithChildren" && !found.0.iter().any(|p| p.name == "children") {
            let (name, kind) = ("children".into(), Some("ReactNode".into()));
            found.0.push(Prop { name, kind, optional: true, about: None });
        }
    }

    fn members(&self, members: &'a [TsTypeElement], found: &mut (Vec<Prop>, bool)) {
        for member in members {
            let (key, optional, kind) = match member {
                TsTypeElement::TsPropertySignature(p) => {
                    (&p.key, p.optional, p.type_ann.as_ref().map(|t| t.type_ann.span()))
                }
                TsTypeElement::TsMethodSignature(m) => (&m.key, m.optional, None),
                _ => {
                    found.1 = true;
                    continue;
                }
            };
            let name = match &**key {
                Expr::Ident(i) => i.sym.to_string(),
                Expr::Lit(Lit::Str(s)) => s.value.to_string_lossy().into_owned(),
                _ => {
                    found.1 = true;
                    continue;
                }
            };
            if found.0.iter().any(|p| p.name == name) {
                continue;
            }
            let kind = match kind {
                Some(span) => Some(self.shortened(span)),
                None => Some("function".into()),
            };
            found.0.push(Prop { name, kind, optional, about: self.about(member.span()) });
        }
    }

    fn shortened(&self, span: Span) -> String {
        let written = &self.text[range(self.start, span)];
        let words = written.split_whitespace().collect::<Vec<_>>().join(" ");
        match words.char_indices().nth(MOST_TYPE) {
            Some((at, _)) => format!("{}…", &words[..at]),
            None => words,
        }
    }
}

/// What is inside calls such as `memo(…)` and `connect(…)(…)`.
fn innermost(expr: &Expr) -> &Expr {
    let mut at = uncast(expr);
    while let Expr::Call(CallExpr { callee: Callee::Expr(_), args, .. }) = at
        && let Some(first) = args.first()
    {
        at = uncast(&first.expr);
    }
    at
}

trait Styled {
    fn is_styled(&self) -> bool;
}

impl Styled for Expr {
    fn is_styled(&self) -> bool {
        match self {
            Expr::Ident(i) => i.sym == *"styled",
            Expr::Member(m) => m.obj.is_styled(),
            Expr::Call(CallExpr { callee: Callee::Expr(callee), .. }) => callee.is_styled(),
            _ => false,
        }
    }
}

/// Whether a function draws something: it has JSX in it, or makes elements by hand.
fn draws<'a>(f: &'a (impl VisitWith<Drawing> + 'a)) -> bool {
    let mut drawing = Drawing(false);
    f.visit_children_with(&mut drawing);
    drawing.0
}

struct Drawing(bool);

impl Visit for Drawing {
    fn visit_jsx_element(&mut self, _: &JSXElement) {
        self.0 = true;
    }
    fn visit_jsx_fragment(&mut self, _: &JSXFragment) {
        self.0 = true;
    }
    fn visit_call_expr(&mut self, call: &CallExpr) {
        let name = match &call.callee {
            Callee::Expr(callee) => match &**callee {
                Expr::Ident(i) => Some(&i.sym),
                Expr::Member(MemberExpr { prop: MemberProp::Ident(i), .. }) => Some(&i.sym),
                _ => None,
            },
            _ => None,
        };
        if matches!(name, Some(n) if matches!(&**n, "createElement" | "cloneElement" | "createPortal"))
        {
            self.0 = true;
        }
        call.visit_children_with(self);
    }
}
