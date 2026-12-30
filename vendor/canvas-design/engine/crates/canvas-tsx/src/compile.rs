//! TSX to the JavaScript module a page runs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use swc_common::errors::{DiagnosticBuilder, Emitter, HANDLER, Handler, Level};
use swc_common::source_map::SourceMapGenConfig;
use swc_common::sync::Lrc;
use swc_common::{
    BytePos, DUMMY_SP, FileName, GLOBALS, Globals, LineCol, Mark, SourceMap, Span, Spanned,
};
use swc_ecma_ast::*;
use swc_ecma_codegen::text_writer::JsWriter;
use swc_ecma_codegen::{Config, Emitter as CodeEmitter};
use swc_ecma_transforms_base::fixer::fixer;
use swc_ecma_transforms_base::hygiene::hygiene;
use swc_ecma_transforms_base::resolver;
use swc_ecma_transforms_react::{Options as JsxOptions, Runtime, react};
use swc_ecma_transforms_typescript::strip;
use swc_ecma_visit::{Visit, VisitMut, VisitMutWith, VisitWith};

use crate::diagnostic::{Diagnostic, Diagnostics, Severity, position};
use crate::parse::{Parsed, parse, split_bom, with_stack};
use crate::tree::{
    Element, ID_ATTR, Tree, bound_names, key_name, literal, object_of, tweaks_declaration,
};

/// How to compile.
#[derive(Clone, Debug)]
pub struct CompileOptions {
    /// Put a `data-dc-id` on every element. Leave it on for the canvas, and for an export whose
    /// links or comments use the ids. Off, ids written in the source are left out as well.
    pub ids: bool,
    /// Also make a source map, so an error at run time can name its line in the TSX.
    pub source_map: bool,
    /// Drop the whitespace, for exports.
    pub minify: bool,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self { ids: true, source_map: true, minify: false }
    }
}

/// A compiled file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Compiled {
    /// An ES module. JSX becomes calls to `react/jsx-runtime`, and imports stay as written, so the
    /// page resolves both with an import map. It is safe inside an inline `<script>`.
    pub code: String,
    /// The source map, as JSON.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_map: Option<String>,
    pub elements: Vec<Element>,
    /// The controls declared by `export const tweaks = { … }`, in source order.
    pub tweaks: Vec<Tweak>,
    /// What the source imports, for the canvas to check. `react/jsx-runtime` is not listed.
    pub imports: Vec<Import>,
    /// The names it exports, `default` among them.
    pub exports: Vec<String>,
    pub warnings: Vec<Diagnostic>,
}

/// One entry of a file's `tweaks` export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tweak {
    pub name: String,
    pub value: Value,
}

/// A module the code asks for. Type-only imports are left out, since they are gone once compiled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Import {
    /// None for `import(expression)`, which could load anything.
    pub from: Option<String>,
    /// The names an `import { … } from` takes, without those that are only types.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<ImportedName>,
    pub line: usize,
    pub column: usize,
}

/// One name taken from a module: `import { name as local }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedName {
    /// The name in the module. `default` for its default export, and `*` for all of it.
    pub name: String,
    /// What this file calls it.
    pub local: String,
}

/// What a file imports.
pub(crate) fn imports(text: &str, parsed: &Parsed) -> Vec<Import> {
    Links::of(text, parsed).imports
}

/// Compile one TSX file. `file` names it in messages and in the source map.
pub fn compile(
    file: &str,
    source: &str,
    options: &CompileOptions,
) -> Result<Compiled, Diagnostics> {
    with_stack(file, source, || {
        let (_, text) = split_bom(source);
        GLOBALS.set(&Globals::new(), || compile_text(file, text, options))
    })
}

fn compile_text(file: &str, text: &str, options: &CompileOptions) -> Result<Compiled, Diagnostics> {
    let mut parsed = parse(file, text)?;
    let tree = Tree::new(file, text, &parsed);
    let Links { imports, exports, .. } = Links::of(text, &parsed);

    let mut warnings = tree.warnings.clone();
    let tweaks = read_tweaks(file, text, &parsed, &mut warnings);

    let ids = tree.nodes.iter().map(|n| (n.range.start, n.id.clone())).collect();
    let module = std::mem::take(&mut parsed.module.body);
    let mut module = Module { body: module, ..parsed.module.clone() };
    module.visit_mut_with(&mut WriteIds { parsed: &parsed, ids, write: options.ids });

    let (program, found) = reporting(|| {
        let unresolved = Mark::new();
        let top_level = Mark::new();
        let jsx = JsxOptions {
            runtime: Some(Runtime::Automatic),
            throw_if_namespace: Some(false),
            ..Default::default()
        };
        Program::Module(module)
            .apply(resolver(unresolved, top_level, true))
            .apply(strip(unresolved, top_level))
            .apply(react(
                parsed.source_map.clone(),
                None::<swc_common::comments::NoopComments>,
                jsx,
                None,
                top_level,
                unresolved,
            ))
            .apply(hygiene())
            .apply(fixer(None))
    });
    let mut errors = vec![];
    for (severity, span, message) in found {
        let at = span.map_or(0..0, |span| parsed.range(span));
        let diagnostic = Diagnostic::new(severity, file, text, at, message);
        match severity {
            Severity::Error => errors.push(diagnostic),
            Severity::Warning => warnings.push(diagnostic),
        }
    }
    if !errors.is_empty() {
        return Err(Diagnostics(errors));
    }

    let (code, source_map) = print(file, &program, &parsed.source_map, options);
    let elements = tree.elements(text);
    Ok(Compiled { code, source_map, elements, tweaks, imports, exports, warnings })
}

fn read_tweaks(
    file: &str,
    text: &str,
    parsed: &Parsed,
    warnings: &mut Vec<Diagnostic>,
) -> Vec<Tweak> {
    let Some(declaration) = tweaks_declaration(&parsed.module) else { return vec![] };
    let mut warn = |span: Span, message: &str| {
        let at = parsed.range(span);
        warnings.push(Diagnostic::new(Severity::Warning, file, text, at, message));
    };
    let Some(object) = declaration.init.as_deref().and_then(object_of) else {
        warn(
            declaration.span,
            "tweaks has to be an object written out here, with one entry per control.",
        );
        return vec![];
    };
    let mut tweaks = vec![];
    for prop in &object.props {
        let entry = match prop {
            PropOrSpread::Prop(prop) => match &**prop {
                Prop::KeyValue(kv) => key_name(&kv.key).zip(literal(&kv.value)),
                _ => None,
            },
            PropOrSpread::Spread(_) => None,
        };
        match entry {
            Some((name, value)) => tweaks.push(Tweak { name, value }),
            None => warn(prop.span(), "This tweak is left out, because it is not plain data."),
        }
    }
    tweaks
}

pub(crate) fn print(
    file: &str,
    program: &Program,
    source_map: &Lrc<SourceMap>,
    options: &CompileOptions,
) -> (String, Option<String>) {
    let mut code = vec![];
    let mut mappings: Vec<(BytePos, LineCol)> = vec![];
    let writer = JsWriter::new(
        source_map.clone(),
        "\n",
        &mut code,
        options.source_map.then_some(&mut mappings),
    );
    let mut emitter = CodeEmitter {
        cfg: Config::default()
            .with_target(EsVersion::Es2022)
            .with_inline_script(true)
            .with_minify(options.minify),
        cm: source_map.clone(),
        comments: None,
        wr: writer,
    };
    emitter.emit_program(program).expect("writing to memory cannot fail");
    let code = String::from_utf8(code).expect("generated code is UTF-8");
    let map = options.source_map.then(|| {
        let map = source_map.build_source_map(&mappings, None, MapConfig { file });
        let mut json = vec![];
        map.to_writer(&mut json).expect("writing to memory cannot fail");
        String::from_utf8(json).expect("a source map is UTF-8")
    });
    (code, map)
}

struct MapConfig<'a> {
    file: &'a str,
}

impl SourceMapGenConfig for MapConfig<'_> {
    fn file_name_to_source(&self, _: &FileName) -> String {
        self.file.to_string()
    }

    fn inline_sources_content(&self, _: &FileName) -> bool {
        true
    }
}

/// Run passes and get what they report, which they would print otherwise.
pub(crate) fn reporting<T>(work: impl FnOnce() -> T) -> (T, Vec<Report>) {
    let found = Found::default();
    let handler = Handler::with_emitter(true, false, Box::new(found.clone()));
    let done = HANDLER.set(&handler, work);
    let reports = std::mem::take(&mut *found.0.lock().unwrap());
    (done, reports)
}

/// What the passes report, kept as data instead of printed.
#[derive(Clone, Default)]
struct Found(Arc<Mutex<Vec<Report>>>);

pub(crate) type Report = (Severity, Option<Span>, String);

impl Emitter for Found {
    fn emit(&mut self, db: &mut DiagnosticBuilder<'_>) {
        let severity = match db.level {
            Level::Bug | Level::Fatal | Level::PhaseFatal | Level::Error => Severity::Error,
            Level::Warning => Severity::Warning,
            _ => return,
        };
        self.0.lock().unwrap().push((severity, db.span.primary_span(), db.message()));
    }
}

/// Puts each element's id on it, first among its props. A component that hands its props on
/// (`<button {...props}>`) then passes along the id it was used with, so a click on a button finds
/// the `<Button>` in the design rather than the inside of the component.
struct WriteIds<'a> {
    parsed: &'a Parsed,
    ids: HashMap<usize, String>,
    write: bool,
}

impl VisitMut for WriteIds<'_> {
    fn visit_mut_jsx_element(&mut self, element: &mut JSXElement) {
        element.visit_mut_children_with(self);
        let Some(id) = self.ids.get(&self.parsed.range(element.span).start) else { return };
        let attrs = &mut element.opening.attrs;
        attrs.retain(|attr| {
            !matches!(attr, JSXAttrOrSpread::JSXAttr(JSXAttr { name: JSXAttrName::Ident(name), .. })
                if &*name.sym == ID_ATTR)
        });
        if self.write {
            let attr = JSXAttr {
                span: DUMMY_SP,
                name: JSXAttrName::Ident(IdentName::new(ID_ATTR.into(), DUMMY_SP)),
                value: Some(JSXAttrValue::Str(id.as_str().into())),
            };
            attrs.insert(0, JSXAttrOrSpread::JSXAttr(attr));
        }
    }
}

struct Links<'a> {
    text: &'a str,
    parsed: &'a Parsed,
    imports: Vec<Import>,
    exports: Vec<String>,
}

impl<'a> Links<'a> {
    fn of(text: &'a str, parsed: &'a Parsed) -> Self {
        let mut links = Self { text, parsed, imports: vec![], exports: vec![] };
        parsed.module.visit_with(&mut links);
        links
    }

    fn import(&mut self, from: Option<String>, names: Vec<ImportedName>, span: Span) {
        let (line, column) = position(self.text, self.parsed.range(span).start);
        self.imports.push(Import { from, names, line, column });
    }
}

fn imported(specifier: &ImportSpecifier) -> Option<ImportedName> {
    let local = specifier.local().sym.to_string();
    let name = match specifier {
        ImportSpecifier::Named(n) if n.is_type_only => return None,
        ImportSpecifier::Named(n) => n.imported.as_ref().map_or_else(|| local.clone(), exported),
        ImportSpecifier::Default(_) => "default".into(),
        ImportSpecifier::Namespace(_) => "*".into(),
    };
    Some(ImportedName { name, local })
}

fn exported(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Ident(i) => i.sym.to_string(),
        ModuleExportName::Str(s) => s.value.to_string_lossy().into_owned(),
    }
}

impl Visit for Links<'_> {
    fn visit_import_decl(&mut self, decl: &ImportDecl) {
        let types_only = decl.type_only
            || (!decl.specifiers.is_empty()
                && decl
                    .specifiers
                    .iter()
                    .all(|s| matches!(s, ImportSpecifier::Named(n) if n.is_type_only)));
        if !types_only {
            let names = decl.specifiers.iter().filter_map(imported).collect();
            self.import(Some(decl.src.value.to_string_lossy().into_owned()), names, decl.span);
        }
    }

    fn visit_export_all(&mut self, decl: &ExportAll) {
        if !decl.type_only {
            self.import(Some(decl.src.value.to_string_lossy().into_owned()), vec![], decl.span);
            self.exports.push("*".into());
        }
    }

    fn visit_named_export(&mut self, decl: &NamedExport) {
        if decl.type_only {
            return;
        }
        if let Some(src) = &decl.src {
            self.import(Some(src.value.to_string_lossy().into_owned()), vec![], decl.span);
        }
        for specifier in &decl.specifiers {
            match specifier {
                ExportSpecifier::Named(n) if n.is_type_only => {}
                ExportSpecifier::Named(n) => {
                    self.exports.push(exported(n.exported.as_ref().unwrap_or(&n.orig)));
                }
                ExportSpecifier::Namespace(n) => self.exports.push(exported(&n.name)),
                ExportSpecifier::Default(d) => self.exports.push(d.exported.sym.to_string()),
            }
        }
    }

    fn visit_export_decl(&mut self, export: &ExportDecl) {
        match &export.decl {
            Decl::Fn(f) => self.exports.push(f.ident.sym.to_string()),
            Decl::Class(c) => self.exports.push(c.ident.sym.to_string()),
            Decl::TsEnum(e) => self.exports.push(e.id.sym.to_string()),
            Decl::Var(var) => self.exports.extend(bound_names(var)),
            _ => {}
        }
        export.visit_children_with(self);
    }

    fn visit_export_default_decl(&mut self, decl: &ExportDefaultDecl) {
        if !matches!(decl.decl, DefaultDecl::TsInterfaceDecl(_)) {
            self.exports.push("default".into());
        }
        decl.visit_children_with(self);
    }

    fn visit_export_default_expr(&mut self, expr: &ExportDefaultExpr) {
        self.exports.push("default".into());
        expr.visit_children_with(self);
    }

    fn visit_call_expr(&mut self, call: &CallExpr) {
        if let Callee::Import(import) = &call.callee {
            let from = match call.args.first().map(|a| &*a.expr) {
                Some(Expr::Lit(Lit::Str(s))) => Some(s.value.to_string_lossy().into_owned()),
                _ => None,
            };
            self.import(from, vec![], import.span);
        }
        call.visit_children_with(self);
    }
}
