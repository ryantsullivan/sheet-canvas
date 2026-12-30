//! Reading a source file into a syntax tree.

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use swc_common::comments::Comments;
use swc_common::sync::Lrc;
use swc_common::{BytePos, FileName, SourceFile, SourceMap, Span, Spanned};
use swc_ecma_ast::{BinExpr, Expr, IfStmt, JSXElement, JSXFragment, Module, Pat, Stmt, TsType};
use swc_ecma_parser::{EsSyntax, Parser, StringInput, Syntax, TsSyntax};
use swc_ecma_visit::{Visit, VisitWith};

use crate::diagnostic::{Diagnostic, Diagnostics, Severity};

/// The longest source that is read. Artboards are far smaller; pictures belong in asset files.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

pub(crate) struct Parsed {
    pub module: Module,
    pub source_map: Lrc<SourceMap>,
    pub start: BytePos,
}

impl Parsed {
    /// Where a span sits in the text that was parsed.
    pub fn range(&self, span: Span) -> Range<usize> {
        range(self.start, span)
    }
}

/// Where a span sits in a text that starts at `start`.
pub(crate) fn range(start: BytePos, span: Span) -> Range<usize> {
    let at = |pos: BytePos| pos.0.saturating_sub(start.0) as usize;
    at(span.lo)..at(span.hi)
}

/// A leading byte order mark, which the parser would otherwise drop and shift every offset by.
pub(crate) fn split_bom(source: &str) -> (&str, &str) {
    source.split_at(if source.starts_with('\u{feff}') { 3 } else { 0 })
}

/// Parse the TSX in `text`, which has no byte order mark.
pub(crate) fn parse(file: &str, text: &str) -> Result<Parsed, Diagnostics> {
    let syntax = Syntax::Typescript(TsSyntax { tsx: true, ..Default::default() });
    if text.len() > MAX_SOURCE_BYTES {
        let message = format!(
            "This file is larger than {} KB. Move pictures and data into files of their own.",
            MAX_SOURCE_BYTES / 1024
        );
        return Err(refused(file, text, message));
    }
    parse_with(file, text, syntax, None)
}

/// The longest file of an app or a package that is read. Packages come as single files that are much
/// longer than what people write.
pub const MAX_LINKED_BYTES: usize = 2 * 1024 * 1024;

/// Parse a file of an app or a package, by what its name says it holds. A script that uses `require`
/// is read as strict code too, because that is how it will run.
pub(crate) fn parse_any(
    file: &str,
    text: &str,
    comments: Option<&dyn Comments>,
) -> Result<Parsed, Diagnostics> {
    if text.len() > MAX_LINKED_BYTES {
        let most = MAX_LINKED_BYTES / 1024 / 1024;
        let message =
            format!("This file is larger than {most} MB, which is the most that is read.");
        return Err(refused(file, text, message));
    }
    if brackets(text) > MOST_BRACKETS {
        return Err(refused(file, text, "This code nests too deeply to be read.".into()));
    }
    let typed = |tsx| Syntax::Typescript(TsSyntax { tsx, decorators: true, ..Default::default() });
    let syntax = match file.rsplit_once('.').map(|(_, extension)| extension) {
        Some("tsx") => typed(true),
        Some("ts" | "mts" | "cts") => typed(false),
        _ => Syntax::Es(EsSyntax {
            jsx: true,
            decorators: true,
            import_attributes: true,
            allow_return_outside_function: true,
            ..Default::default()
        }),
    };
    parse_with(file, text, syntax, comments)
}

/// How many brackets may be open at once in a file of an app or a package, before it is parsed. No code
/// comes near it.
const MOST_BRACKETS: usize = 20_000;

/// The most brackets that are open at once, more or less: those in strings count too.
fn brackets(text: &str) -> usize {
    let (mut open, mut most) = (0_usize, 0);
    for byte in text.bytes() {
        match byte {
            b'(' | b'[' | b'{' => open += 1,
            b')' | b']' | b'}' => open = open.saturating_sub(1),
            _ => {}
        }
        most = most.max(open);
    }
    most
}

fn refused(file: &str, text: &str, message: String) -> Diagnostics {
    Diagnostics(vec![Diagnostic::new(Severity::Error, file, text, 0..0, message)])
}

fn parse_with(
    file: &str,
    text: &str,
    syntax: Syntax,
    comments: Option<&dyn Comments>,
) -> Result<Parsed, Diagnostics> {
    let source_map: Lrc<SourceMap> = Default::default();
    let source: Lrc<SourceFile> =
        source_map.new_source_file(FileName::Custom(file.to_string()).into(), text.to_string());
    let mut parser = Parser::new(syntax, StringInput::from(&*source), comments);
    // The parser gives up with a panic on a few kinds of broken code.
    let read = catch_unwind(AssertUnwindSafe(|| (parser.parse_module(), parser.take_errors())));
    let Ok((parsed, mut errors)) = read else { return Err(crashed(file, text)) };
    let last = match parsed {
        Ok(module) if errors.is_empty() => {
            if let Some(span) = too_deep(&module) {
                let at = range(source.start_pos, span);
                let message = format!(
                    "This code nests more than {MAX_DEPTH} levels deep. Split it into smaller parts."
                );
                return Err(Diagnostics(vec![Diagnostic::new(
                    Severity::Error,
                    file,
                    text,
                    at,
                    message,
                )]));
            }
            return Ok(Parsed { module, source_map, start: source.start_pos });
        }
        Ok(_) => None,
        Err(error) => Some(error),
    };
    errors.extend(last);
    let mut found: Vec<(Range<usize>, String)> = errors
        .into_iter()
        .map(|e| (range(source.start_pos, e.span()), e.kind().msg().into_owned()))
        .collect();
    found.sort_by_key(|(at, _)| at.start);
    found.dedup();
    Err(Diagnostics(
        found
            .into_iter()
            .map(|(at, message)| Diagnostic::new(Severity::Error, file, text, at, message))
            .collect(),
    ))
}

/// How deep code may nest. Real code stays far below it. Past it the output, which is indented,
/// would grow with the square of the source.
const MAX_DEPTH: usize = 1000;

/// The place where the code nests too deeply, if it does.
fn too_deep(module: &Module) -> Option<Span> {
    struct Depth {
        now: usize,
        found: Option<Span>,
    }
    impl Depth {
        fn enter<T: VisitWith<Self> + Spanned>(&mut self, node: &T) {
            if self.now >= MAX_DEPTH {
                self.found.get_or_insert(node.span());
            }
            if self.found.is_none() {
                self.now += 1;
                node.visit_children_with(self);
                self.now -= 1;
            }
        }
    }
    impl Visit for Depth {
        fn visit_expr(&mut self, node: &Expr) {
            self.enter(node);
        }
        fn visit_stmt(&mut self, node: &Stmt) {
            self.enter(node);
        }
        // Long sums and `else if` go on without going deeper.
        fn visit_bin_expr(&mut self, node: &BinExpr) {
            self.now -= 1;
            node.left.visit_with(self);
            self.now += 1;
            node.right.visit_with(self);
        }
        fn visit_if_stmt(&mut self, node: &IfStmt) {
            node.test.visit_with(self);
            node.cons.visit_with(self);
            self.now -= 1;
            node.alt.visit_with(self);
            self.now += 1;
        }
        fn visit_jsx_element(&mut self, node: &JSXElement) {
            self.enter(node);
        }
        fn visit_jsx_fragment(&mut self, node: &JSXFragment) {
            self.enter(node);
        }
        fn visit_ts_type(&mut self, node: &TsType) {
            self.enter(node);
        }
        fn visit_pat(&mut self, node: &Pat) {
            self.enter(node);
        }
    }
    let mut depth = Depth { now: 0, found: None };
    module.visit_with(&mut depth);
    depth.found
}

fn crashed(file: &str, text: &str) -> Diagnostics {
    let message = "The compiler could not read this code. Look for JSX that is not valid.";
    Diagnostics(vec![Diagnostic::new(Severity::Error, file, text, 0..0, message)])
}

/// The parser recurses as deep as the code nests, before [`too_deep`] can say no, and a stack that
/// runs out would end the whole engine. The work gets a stack that its source fits in, however that
/// nests; only the pages it touches use memory.
const STACK_PER_BYTE: usize = 2 << 10;

/// Run `work` on a stack of its own. A panic in it becomes an error about the file, as long as the
/// binary unwinds.
pub(crate) fn with_stack<T: Send>(
    file: &str,
    source: &str,
    work: impl FnOnce() -> Result<T, Diagnostics> + Send,
) -> Result<T, Diagnostics> {
    // What is longer is refused before it is parsed.
    let stack = source.len().clamp(MAX_SOURCE_BYTES, MAX_LINKED_BYTES) * STACK_PER_BYTE;
    std::thread::scope(|scope| {
        let builder = std::thread::Builder::new().name("tsx".into()).stack_size(stack);
        match builder.spawn_scoped(scope, work) {
            Ok(thread) => thread.join().unwrap_or_else(|_| Err(crashed(file, source))),
            Err(error) => {
                let message = format!("The compiler could not start: {error}. Try again.");
                let problem = Diagnostic::new(Severity::Error, file, source, 0..0, message);
                Err(Diagnostics(vec![problem]))
            }
        }
    })
}
