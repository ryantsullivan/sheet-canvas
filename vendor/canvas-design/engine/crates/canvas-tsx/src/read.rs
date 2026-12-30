//! What a file writes down in plain values, for a canvas that checks code against a design system.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use swc_common::{GLOBALS, Globals, Mark, Spanned, SyntaxContext};
use swc_ecma_ast::*;
use swc_ecma_transforms_base::resolver;
use swc_ecma_visit::{Visit, VisitWith};

use crate::compile::{Import, imports};
use crate::diagnostic::{Diagnostics, position};
use crate::parse::{Parsed, parse, split_bom, with_stack};
use crate::tree::{Element, Tree, key_name, literal, object_of, uncast};

/// A file as a checker reads it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub elements: Vec<Element>,
    pub imports: Vec<Import>,
    /// The strings and numbers in the code, in source order. Words written as JSX text are in
    /// [`Element::texts`] instead.
    pub literals: Vec<Literal>,
    /// Every name the file binds anywhere, imports and parameters included. A component whose name is
    /// not among them does not exist when the code runs.
    pub names: BTreeSet<String>,
    /// The names that some element takes its `style` from: `card` and `rows` in
    /// `style={wide ? card : rows[tone]}`, and `card` in `style={{ ...card, gap: 4 }}`.
    pub styles: BTreeSet<String>,
}

/// One string or number written in the code.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Literal {
    /// A string or a number. What a template literal works out as it runs reads `${}`.
    pub value: Value,
    /// The names it is given under, outermost first: `const card = { color: '#fff' }` has `card` and
    /// `color`, and `style={{ gap: 4 }}` has `style` and `gap`. It starts afresh at each element, and
    /// is empty for what an element shows as its children.
    pub path: Vec<String>,
    /// True when this is all that the last name of the path gets, on at least one branch. False for a
    /// part of a sum, an argument of a call or a template with something worked out in it.
    pub whole: bool,
    /// The id of the element whose props or children it is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    pub line: usize,
    pub column: usize,
}

/// Read a file without compiling it.
pub fn read(file: &str, source: &str) -> Result<Reading, Diagnostics> {
    with_stack(file, source, || {
        let (_, text) = split_bom(source);
        let parsed = parse(file, text)?;
        let tree = Tree::new(file, text, &parsed);
        let mut walk = Walk {
            text,
            parsed: &parsed,
            ids: tree.nodes.iter().map(|n| (n.range.start, n.id.as_str())).collect(),
            path: vec![],
            whole: false,
            element: None,
            found: vec![],
            styles: BTreeSet::new(),
            last: (0, 1, 1),
        };
        parsed.module.visit_with(&mut walk);
        Ok(Reading {
            literals: walk.found,
            imports: imports(text, &parsed),
            names: tree.bound.keys().cloned().collect(),
            styles: walk.styles,
            elements: tree.elements(text),
        })
    })
}

/// Every name the code uses or gives to something, globals like `Map` included. The names of props,
/// members and plain tags are not among them, and neither is what another module calls something.
pub(crate) fn names_used(module: &Module) -> HashSet<String> {
    struct Used(HashSet<String>);
    impl Visit for Used {
        fn visit_ident(&mut self, ident: &Ident) {
            self.0.insert(ident.sym.to_string());
        }
        fn visit_jsx_element_name(&mut self, name: &JSXElementName) {
            if !is_plain_tag(name) {
                name.visit_children_with(self);
            }
        }
        fn visit_import_named_specifier(&mut self, name: &ImportNamedSpecifier) {
            name.local.visit_with(self);
        }
        fn visit_named_export(&mut self, export: &NamedExport) {
            if export.src.is_none() {
                export.visit_children_with(self);
            }
        }
        fn visit_export_named_specifier(&mut self, name: &ExportNamedSpecifier) {
            name.orig.visit_with(self);
        }
        fn visit_ts_property_signature(&mut self, prop: &TsPropertySignature) {
            if prop.computed {
                prop.key.visit_with(self);
            }
            prop.type_ann.visit_with(self);
        }
        fn visit_ts_method_signature(&mut self, method: &TsMethodSignature) {
            if method.computed {
                method.key.visit_with(self);
            }
            method.params.visit_with(self);
            method.type_params.visit_with(self);
            method.type_ann.visit_with(self);
        }
    }
    let mut used = Used(HashSet::new());
    module.visit_with(&mut used);
    used.0
}

/// The names that the code uses and does not bind itself, globals included.
pub(crate) fn free_names(module: &Module) -> HashSet<String> {
    struct Free(SyntaxContext, HashSet<String>);
    impl Visit for Free {
        fn visit_ident(&mut self, ident: &Ident) {
            if ident.ctxt == self.0 {
                self.1.insert(ident.sym.to_string());
            }
        }
        fn visit_jsx_element_name(&mut self, name: &JSXElementName) {
            if !is_plain_tag(name) {
                name.visit_children_with(self);
            }
        }
    }
    GLOBALS.set(&Globals::new(), || {
        let (unresolved, top_level) = (Mark::new(), Mark::new());
        let program = Program::Module(module.clone());
        let program = program.apply(resolver(unresolved, top_level, true));
        let mut free = Free(SyntaxContext::empty().apply_mark(unresolved), HashSet::new());
        program.visit_with(&mut free);
        free.1
    })
}

/// `<img>` is the word img, and no name.
fn is_plain_tag(name: &JSXElementName) -> bool {
    matches!(name, JSXElementName::Ident(i) if i.sym.starts_with(|c: char| c.is_lowercase()))
}

/// How many times the file binds each name, imports and parameters included.
pub(crate) fn bound_counts(module: &Module) -> BTreeMap<String, usize> {
    let mut names = Names(BTreeMap::new());
    module.visit_with(&mut names);
    names.0
}

struct Names(BTreeMap<String, usize>);

impl Names {
    fn add(&mut self, ident: &Ident) {
        *self.0.entry(ident.sym.to_string()).or_default() += 1;
    }
}

impl Visit for Names {
    fn visit_binding_ident(&mut self, ident: &BindingIdent) {
        self.add(&ident.id);
    }

    fn visit_fn_decl(&mut self, decl: &FnDecl) {
        self.add(&decl.ident);
        decl.visit_children_with(self);
    }

    fn visit_fn_expr(&mut self, f: &FnExpr) {
        f.ident.iter().for_each(|ident| self.add(ident));
        f.visit_children_with(self);
    }

    fn visit_class_decl(&mut self, decl: &ClassDecl) {
        self.add(&decl.ident);
        decl.visit_children_with(self);
    }

    fn visit_class_expr(&mut self, class: &ClassExpr) {
        class.ident.iter().for_each(|ident| self.add(ident));
        class.visit_children_with(self);
    }

    fn visit_ts_enum_decl(&mut self, decl: &TsEnumDecl) {
        self.add(&decl.id);
    }

    fn visit_ts_import_equals_decl(&mut self, decl: &TsImportEqualsDecl) {
        if !decl.is_type_only {
            self.add(&decl.id);
        }
    }

    fn visit_ts_module_decl(&mut self, decl: &TsModuleDecl) {
        if let (false, TsModuleName::Ident(ident)) = (decl.declare, &decl.id) {
            self.add(ident);
            decl.visit_children_with(self);
        }
    }

    // What is only a type is gone once the code runs.
    fn visit_import_decl(&mut self, decl: &ImportDecl) {
        let is_type =
            |s: &ImportSpecifier| matches!(s, ImportSpecifier::Named(n) if n.is_type_only);
        if !decl.type_only {
            decl.specifiers.iter().filter(|s| !is_type(s)).for_each(|s| self.add(s.local()));
        }
    }
    fn visit_ts_type(&mut self, _: &TsType) {}
    fn visit_ts_type_ann(&mut self, _: &TsTypeAnn) {}
    fn visit_ts_interface_decl(&mut self, _: &TsInterfaceDecl) {}
    fn visit_ts_type_alias_decl(&mut self, _: &TsTypeAliasDecl) {}
}

struct Walk<'a> {
    text: &'a str,
    parsed: &'a Parsed,
    ids: HashMap<usize, &'a str>,
    path: Vec<String>,
    whole: bool,
    element: Option<String>,
    found: Vec<Literal>,
    styles: BTreeSet<String>,
    /// The byte offset, line and column of the last value. Values come in source order, so the text
    /// is counted through once rather than from its start for each of them.
    last: (usize, usize, usize),
}

/// The names whose value an expression can come down to, and not those it only goes by.
fn sources(expr: &Expr, out: &mut BTreeSet<String>) {
    match uncast(expr) {
        Expr::Ident(name) => drop(out.insert(name.sym.to_string())),
        Expr::TsNonNull(e) => sources(&e.expr, out),
        Expr::Member(member) => {
            sources(&member.obj, out);
            // A lookup written in place, as in `{ a: card, b: row }[tone]`.
            for prop in object_of(&member.obj).into_iter().flat_map(|o| &o.props) {
                match prop.as_prop().map(|p| &**p) {
                    Some(Prop::KeyValue(prop)) => sources(&prop.value, out),
                    Some(Prop::Shorthand(name)) => drop(out.insert(name.sym.to_string())),
                    _ => {}
                }
            }
        }
        Expr::OptChain(chain) => {
            if let OptChainBase::Member(member) = &*chain.base {
                sources(&member.obj, out);
            }
        }
        Expr::Cond(cond) => {
            sources(&cond.cons, out);
            sources(&cond.alt, out);
        }
        Expr::Bin(BinExpr { op: BinaryOp::LogicalAnd, right, .. }) => sources(right, out),
        Expr::Bin(BinExpr {
            op: BinaryOp::LogicalOr | BinaryOp::NullishCoalescing,
            left,
            right,
            ..
        }) => {
            sources(left, out);
            sources(right, out);
        }
        Expr::Object(object) => {
            for prop in &object.props {
                if let PropOrSpread::Spread(spread) = prop {
                    sources(&spread.expr, out);
                }
            }
        }
        _ => {}
    }
}

/// The name of a property, with `[…]` for one worked out as the code runs.
fn key(key: &PropName) -> String {
    match key {
        PropName::Num(n) => n.value.to_string(),
        key => key_name(key).unwrap_or_else(|| "[…]".into()),
    }
}

fn member(prop: &MemberProp) -> String {
    match prop {
        MemberProp::Ident(i) => i.sym.to_string(),
        MemberProp::PrivateName(p) => p.name.to_string(),
        MemberProp::Computed(c) => match literal(&c.expr) {
            Some(Value::String(name)) => name,
            _ => "[…]".into(),
        },
    }
}

impl Walk<'_> {
    /// Visit the value given to `name`.
    fn named(&mut self, name: Option<String>, value: &dyn Fn(&mut Self)) {
        let depth = self.path.len();
        self.path.extend(name);
        self.with(true, value);
        self.path.truncate(depth);
    }

    fn with(&mut self, whole: bool, visit: &dyn Fn(&mut Self)) {
        let outer = std::mem::replace(&mut self.whole, whole);
        visit(self);
        self.whole = outer;
    }

    fn add(&mut self, value: Value, whole: bool, at: impl Spanned) {
        let start = self.parsed.range(at.span()).start;
        let (from, line, column) = self.last;
        let (line, column) = match self.text.get(from..start) {
            Some(between) => match position(between, between.len()) {
                (1, columns) => (line, column + columns - 1),
                (lines, columns) => (line + lines - 1, columns),
            },
            None => position(self.text, start),
        };
        self.last = (start, line, column);
        let (path, element) = (self.path.clone(), self.element.clone());
        self.found.push(Literal { value, path, whole, element, line, column });
    }
}

impl Visit for Walk<'_> {
    fn visit_expr(&mut self, expr: &Expr) {
        if let Some(value @ (Value::String(_) | Value::Number(_))) = literal(expr) {
            return self.add(value, self.whole, expr);
        }
        match expr {
            Expr::Cond(cond) => {
                self.with(false, &|w| cond.test.visit_with(w));
                cond.cons.visit_with(self);
                cond.alt.visit_with(self);
            }
            Expr::Bin(BinExpr { op, left, right, .. })
                if matches!(
                    op,
                    BinaryOp::LogicalAnd | BinaryOp::LogicalOr | BinaryOp::NullishCoalescing
                ) =>
            {
                let shows = self.whole && *op != BinaryOp::LogicalAnd;
                self.with(shows, &|w| left.visit_with(w));
                right.visit_with(self);
            }
            Expr::Paren(_)
            | Expr::TsAs(_)
            | Expr::TsConstAssertion(_)
            | Expr::TsSatisfies(_)
            | Expr::Object(_)
            | Expr::Array(_)
            | Expr::JSXElement(_)
            | Expr::JSXFragment(_) => expr.visit_children_with(self),
            _ => self.with(false, &|w| expr.visit_children_with(w)),
        }
    }

    // Tagged ones (css`…`) come here as well.
    fn visit_tpl(&mut self, tpl: &Tpl) {
        let cooked = |q: &TplElement| match &q.cooked {
            Some(text) => text.to_string_lossy().into_owned(),
            None => q.raw.to_string(),
        };
        let text: Vec<String> = tpl.quasis.iter().map(cooked).collect();
        self.add(Value::String(text.join("${}")), false, tpl);
        self.with(false, &|w| tpl.exprs.visit_with(w));
    }

    fn visit_key_value_prop(&mut self, prop: &KeyValueProp) {
        self.named(Some(key(&prop.key)), &|w| prop.value.visit_with(w));
    }

    fn visit_method_prop(&mut self, prop: &MethodProp) {
        self.named(Some(key(&prop.key)), &|w| w.with(false, &|w| prop.function.visit_with(w)));
    }

    fn visit_getter_prop(&mut self, prop: &GetterProp) {
        self.named(Some(key(&prop.key)), &|w| w.with(false, &|w| prop.function.visit_with(w)));
    }

    fn visit_setter_prop(&mut self, prop: &SetterProp) {
        self.named(Some(key(&prop.key)), &|w| w.with(false, &|w| prop.function.visit_with(w)));
    }

    fn visit_class_prop(&mut self, prop: &ClassProp) {
        self.named(Some(key(&prop.key)), &|w| prop.value.visit_with(w));
    }

    fn visit_private_prop(&mut self, prop: &PrivateProp) {
        self.named(Some(prop.key.name.to_string()), &|w| prop.value.visit_with(w));
    }

    fn visit_ts_enum_member(&mut self, member: &TsEnumMember) {
        let name = match &member.id {
            TsEnumMemberId::Ident(i) => i.sym.to_string(),
            TsEnumMemberId::Str(s) => s.value.to_string_lossy().into_owned(),
        };
        self.named(Some(name), &|w| member.init.visit_with(w));
    }

    fn visit_var_declarator(&mut self, decl: &VarDeclarator) {
        let name = match &decl.name {
            Pat::Ident(name) => Some(name.id.sym.to_string()),
            _ => None,
        };
        decl.name.visit_with(self);
        self.named(name, &|w| decl.init.visit_with(w));
    }

    fn visit_assign_pat_prop(&mut self, prop: &AssignPatProp) {
        self.named(Some(prop.key.id.sym.to_string()), &|w| prop.value.visit_with(w));
    }

    // `{ background: bg = '#fff' }` gives a value to `background`.
    fn visit_key_value_pat_prop(&mut self, prop: &KeyValuePatProp) {
        self.named(Some(key(&prop.key)), &|w| match &*prop.value {
            Pat::Assign(assign) => {
                assign.left.visit_with(w);
                assign.right.visit_with(w);
            }
            value => value.visit_with(w),
        });
    }

    fn visit_assign_pat(&mut self, assign: &AssignPat) {
        let name = match &*assign.left {
            Pat::Ident(i) => Some(i.id.sym.to_string()),
            _ => None,
        };
        assign.left.visit_with(self);
        self.named(name, &|w| assign.right.visit_with(w));
    }

    fn visit_assign_expr(&mut self, assign: &AssignExpr) {
        let name = match &assign.left {
            AssignTarget::Simple(SimpleAssignTarget::Ident(i)) => Some(i.id.sym.to_string()),
            AssignTarget::Simple(SimpleAssignTarget::Member(m)) => Some(member(&m.prop)),
            _ => None,
        };
        // `gap += 4` gives it a part, not a value.
        let whole = matches!(
            assign.op,
            AssignOp::Assign | AssignOp::AndAssign | AssignOp::OrAssign | AssignOp::NullishAssign
        );
        self.with(false, &|w| assign.left.visit_with(w));
        self.named(name, &|w| w.with(whole, &|w| assign.right.visit_with(w)));
    }

    fn visit_jsx_element(&mut self, element: &JSXElement) {
        let id = self.ids.get(&self.parsed.range(element.span).start).map(|id| id.to_string());
        let path = std::mem::take(&mut self.path);
        // A fragment has no id, and what it holds belongs to the element around it.
        let outer = self.element.clone();
        self.element = id.or(self.element.take());
        element.opening.attrs.visit_with(self);
        self.with(true, &|w| element.children.visit_with(w));
        self.element = outer;
        self.path = path;
    }

    fn visit_jsx_fragment(&mut self, fragment: &JSXFragment) {
        let path = std::mem::take(&mut self.path);
        self.with(true, &|w| fragment.children.visit_with(w));
        self.path = path;
    }

    fn visit_jsx_attr(&mut self, attr: &JSXAttr) {
        let name = match &attr.name {
            JSXAttrName::Ident(i) => i.sym.to_string(),
            JSXAttrName::JSXNamespacedName(n) => format!("{}:{}", n.ns.sym, n.name.sym),
        };
        if let (
            "style",
            Some(JSXAttrValue::JSXExprContainer(JSXExprContainer {
                expr: JSXExpr::Expr(expr),
                ..
            })),
        ) = (name.as_str(), &attr.value)
        {
            sources(expr, &mut self.styles);
        }
        self.named(Some(name), &|w| match &attr.value {
            Some(JSXAttrValue::Str(s)) => {
                w.add(Value::String(s.value.to_string_lossy().into_owned()), true, s);
            }
            value => value.visit_with(w),
        });
    }

    // Module names and types are not values.
    fn visit_import_decl(&mut self, _: &ImportDecl) {}
    fn visit_named_export(&mut self, _: &NamedExport) {}
    fn visit_export_all(&mut self, _: &ExportAll) {}
    fn visit_ts_type(&mut self, _: &TsType) {}
    fn visit_ts_type_ann(&mut self, _: &TsTypeAnn) {}
    fn visit_ts_interface_decl(&mut self, _: &TsInterfaceDecl) {}
    fn visit_ts_type_alias_decl(&mut self, _: &TsTypeAliasDecl) {}
}
