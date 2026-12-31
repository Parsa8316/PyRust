use crate::parser::ParsedDocument;
use ide_core::{Diagnostic, DiagnosticSeverity};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tree_sitter::Node;

const MAX_DIAGNOSTICS_PER_FILE: usize = 100;

/// Context supplied by `AnalysisHost` so semantic checks stay pure Rust with zero subprocesses.
pub(crate) struct DiagnosticsContext<'a> {
    pub(crate) doc_id: Option<u64>,
    pub(crate) path: Option<&'a Path>,
    pub(crate) workspace_modules: &'a HashSet<String>,
    pub(crate) cold_stdlib_ready: bool,
    pub(crate) resolve_cold_module: &'a dyn Fn(&str) -> bool,
}

impl<'a> DiagnosticsContext<'a> {
    fn is_init_py(&self) -> bool {
        self.path
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == "__init__.py" || n == "__init__.pyi")
    }

    fn module_exists(&self, top_name: &str) -> bool {
        if top_name.is_empty() || top_name == "__future__" {
            return true;
        }
        if PYTHON_BUILTIN_MODULES.contains(&top_name) {
            return true;
        }
        if self.workspace_modules.contains(top_name) {
            return true;
        }
        if let Some(file_dir) = self.path.and_then(Path::parent) {
            if file_dir.join(format!("{top_name}.py")).is_file()
                || file_dir.join(format!("{top_name}.pyi")).is_file()
                || file_dir.join(top_name).join("__init__.py").is_file()
                || file_dir.join(top_name).join("__init__.pyi").is_file()
            {
                return true;
            }
        }
        (self.resolve_cold_module)(top_name)
    }
}

/// Runs all 3 pure-Rust Python diagnostic layers:
/// - Layer A: Tree-sitter `ERROR` / `MISSING` syntax pass (deduplicated)
/// - Layer B: Strict Python indentation & tab/space validator (`E101`-`E104`)
/// - Layer C: Scope-aware semantic & static inspections (`F821`, `E201`-`E203`, `W101`, `W201`-`W206`)
pub(crate) fn collect_diagnostics(
    doc: &ParsedDocument,
    ctx: &DiagnosticsContext<'_>,
) -> Vec<Diagnostic> {
    let source = doc.source();
    let noqa = parse_noqa_lines(source);
    let mut diagnostics = Vec::new();

    // Layer A: Syntax errors and missing tokens from tree-sitter.
    collect_layer_a_syntax(doc, ctx, &mut diagnostics);

    // Layer B: Strict indentation & tab/space validator.
    collect_layer_b_indentation(source, ctx, &mut diagnostics);

    // Layer C: Scope-aware semantic & static inspections.
    collect_layer_c_semantic(doc, ctx, &noqa, &mut diagnostics);

    // Deduplicate identical (line, col, code) entries and sort cleanly.
    let mut seen_keys = HashSet::new();
    diagnostics.retain(|d| seen_keys.insert((d.line, d.col, d.code.clone(), d.message.clone())));
    diagnostics.sort_by_key(|d| (d.severity, d.line, d.col, d.start_byte));
    diagnostics.truncate(MAX_DIAGNOSTICS_PER_FILE);
    diagnostics
}

fn push_diag(
    out: &mut Vec<Diagnostic>,
    ctx: &DiagnosticsContext<'_>,
    line: u32,
    col: u32,
    end_line: u32,
    end_col: u32,
    start_byte: usize,
    end_byte: usize,
    severity: DiagnosticSeverity,
    code: &str,
    message: String,
) {
    if out.len() >= MAX_DIAGNOSTICS_PER_FILE * 2 {
        return;
    }
    let clamped_end_col = if end_line == line {
        end_col.max(col + 1)
    } else {
        end_col.max(1)
    };
    out.push(Diagnostic {
        doc_id: ctx.doc_id,
        path: ctx.path.map(Path::to_path_buf),
        line,
        col,
        end_line,
        end_col: clamped_end_col,
        start_byte: start_byte as u32,
        end_byte: end_byte.max(start_byte) as u32,
        severity,
        code: Some(code.to_owned()),
        message,
    });
}

fn push_node_diag(
    out: &mut Vec<Diagnostic>,
    doc: &ParsedDocument,
    ctx: &DiagnosticsContext<'_>,
    node: Node<'_>,
    severity: DiagnosticSeverity,
    code: &str,
    message: String,
) {
    let start_byte = node.start_byte().min(doc.source().len());
    let end_byte = node.end_byte().min(doc.source().len()).max(start_byte);
    let (line, col) = doc.byte_to_line_col(start_byte);
    let (end_line, end_col) = doc.byte_to_line_col(end_byte);
    push_diag(
        out, ctx, line, col, end_line, end_col, start_byte, end_byte, severity, code, message,
    );
}

// ============================================================================
// `# noqa` Parsing
// ============================================================================

#[derive(Default)]
struct NoqaLine {
    all: bool,
    codes: HashSet<String>,
}

impl NoqaLine {
    fn suppresses(&self, code: &str) -> bool {
        self.all || self.codes.contains(code)
    }
}

fn parse_noqa_lines(source: &str) -> Vec<NoqaLine> {
    let mut result = Vec::new();
    let mut in_triple: Option<(char, bool)> = None;
    for raw_line in source.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let mut entry = NoqaLine::default();
        if let Some(comment) = find_line_comment(line, &mut in_triple) {
            let lower = comment.to_ascii_lowercase();
            if let Some(idx) = lower.find("noqa") {
                let before_ok = lower
                    .get(..idx)
                    .and_then(|s| s.chars().next_back())
                    .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_');
                if before_ok {
                    let after = lower[idx + 4..].trim_start();
                    if let Some(rest) = after.strip_prefix(':') {
                        for tok in rest.split(|c: char| c == ',' || c.is_whitespace()) {
                            let code = tok.trim();
                            if code.is_empty() {
                                continue;
                            }
                            if !code.chars().all(|c| c.is_ascii_alphanumeric()) {
                                break;
                            }
                            entry.codes.insert(code.to_ascii_uppercase());
                        }
                        if entry.codes.is_empty() {
                            entry.all = true;
                        }
                    } else {
                        entry.all = true;
                    }
                }
            }
        }
        result.push(entry);
    }
    result
}

fn is_suppressed(noqa: &[NoqaLine], line: u32, code: &str) -> bool {
    noqa.get(line as usize)
        .is_some_and(|n| n.suppresses(code))
}

fn find_line_comment<'a>(line: &'a str, in_triple: &mut Option<(char, bool)>) -> Option<&'a str> {
    let mut chars = line.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if let Some((quote, is_raw)) = *in_triple {
            if !is_raw && ch == '\\' {
                let _ = chars.next();
                continue;
            }
            if ch == quote
                && line
                    .get(idx..)
                    .is_some_and(|rest| {
                        let mut q = rest.chars();
                        q.next() == Some(quote)
                            && q.next() == Some(quote)
                            && q.next() == Some(quote)
                    })
            {
                *in_triple = None;
                let _ = chars.next();
                let _ = chars.next();
                continue;
            }
            continue;
        }
        match ch {
            '#' => return line.get(idx + 1..),
            '\'' | '"' => {
                let quote = ch;
                let is_raw = has_raw_string_prefix(line.as_bytes(), idx);
                let is_triple = line.get(idx..).is_some_and(|rest| {
                    let mut q = rest.chars();
                    q.next() == Some(quote) && q.next() == Some(quote) && q.next() == Some(quote)
                });
                if is_triple {
                    *in_triple = Some((quote, is_raw));
                    let _ = chars.next();
                    let _ = chars.next();
                } else {
                    while let Some((_, sc)) = chars.next() {
                        if !is_raw && sc == '\\' {
                            let _ = chars.next();
                            continue;
                        }
                        if sc == quote {
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn has_raw_string_prefix(bytes: &[u8], quote_idx: usize) -> bool {
    let mut j = quote_idx;
    while j > 0 && matches!(bytes[j - 1], b'r' | b'R' | b'b' | b'B' | b'u' | b'U' | b'f' | b'F') {
        j -= 1;
    }
    if j > 0 && (bytes[j - 1].is_ascii_alphanumeric() || bytes[j - 1] == b'_') {
        return false;
    }
    bytes[j..quote_idx].iter().any(|&b| b == b'r' || b == b'R')
}

// ============================================================================
// Layer A: Tree-sitter Syntax & MISSING Pass
// ============================================================================

fn collect_layer_a_syntax(
    doc: &ParsedDocument,
    ctx: &DiagnosticsContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let root = doc.root_node();
    if !root.has_error() {
        return;
    }
    let mut emitted_spans: Vec<(usize, usize)> = Vec::new();
    let mut stack = vec![root];

    while let Some(node) = stack.pop() {
        if diagnostics.len() >= MAX_DIAGNOSTICS_PER_FILE {
            break;
        }

        if node.is_missing() {
            let start_byte = node.start_byte().min(doc.source().len());
            let end_byte = node.end_byte().min(doc.source().len()).max(start_byte);
            if emitted_spans
                .iter()
                .any(|&(s, e)| start_byte >= s && end_byte <= e && e > s)
            {
                continue;
            }
            let (line, col) = doc.byte_to_line_col(start_byte);
            let (end_line, end_col) = doc.byte_to_line_col(end_byte);
            let message = missing_node_message(node.kind());
            emitted_spans.push((start_byte, end_byte));
            push_diag(
                diagnostics,
                ctx,
                line,
                col,
                end_line,
                end_col,
                start_byte,
                end_byte,
                DiagnosticSeverity::Error,
                "E001",
                message,
            );
            continue;
        }

        if node.is_error() {
            let start_byte = node.start_byte().min(doc.source().len());
            let end_byte = node.end_byte().min(doc.source().len()).max(start_byte);
            if emitted_spans
                .iter()
                .any(|&(s, e)| start_byte >= s && end_byte <= e)
            {
                continue;
            }
            let (line, col) = doc.byte_to_line_col(start_byte);
            let (end_line, end_col) = doc.byte_to_line_col(end_byte);
            let snippet = compact_snippet(doc.node_text(node));
            let message = if snippet.is_empty() {
                "SyntaxError: invalid syntax".to_owned()
            } else {
                format!("SyntaxError: invalid syntax near '{snippet}'")
            };
            emitted_spans.push((start_byte, end_byte));
            push_diag(
                diagnostics,
                ctx,
                line,
                col,
                end_line,
                end_col,
                start_byte,
                end_byte,
                DiagnosticSeverity::Error,
                "E001",
                message,
            );
            continue;
        }

        if node.has_error() {
            let mut cursor = node.walk();
            let children: Vec<_> = node.children(&mut cursor).collect();
            for child in children.into_iter().rev() {
                if child.has_error() || child.is_error() || child.is_missing() {
                    stack.push(child);
                }
            }
        }
    }
}

fn missing_node_message(kind: &str) -> String {
    match kind {
        "" | "ERROR" => "SyntaxError: missing expected token".to_owned(),
        ":" => "SyntaxError: expected ':'".to_owned(),
        ")" => "SyntaxError: unclosed '('".to_owned(),
        "]" => "SyntaxError: unclosed '['".to_owned(),
        "}" => "SyntaxError: unclosed '{'".to_owned(),
        other => format!("SyntaxError: expected '{other}'"),
    }
}

fn compact_snippet(raw: &str) -> String {
    let first_line = raw.lines().next().unwrap_or("").trim();
    let mut out = String::new();
    for ch in first_line.chars().take(36) {
        out.push(ch);
    }
    if first_line.chars().count() > 36 {
        out.push_str("...");
    }
    out
}

// ============================================================================
// Layer B: Strict Python Indentation & Tab/Space Validator (E101 - E104)
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum IndentStyle {
    Spaces,
    Tabs,
    Mixed,
}

fn collect_layer_b_indentation(
    source: &str,
    ctx: &DiagnosticsContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut indent_stack: Vec<usize> = vec![0];
    let mut block_style: Option<IndentStyle> = None;
    let mut expect_indent: Option<u32> = None;
    let mut paren_depth: usize = 0;
    let mut in_triple: Option<(char, bool)> = None;
    let mut prev_continued = false;
    let mut logical_is_header = false;
    let mut last_code_char: Option<char> = None;
    let mut last_code_line: u32 = 0;
    let mut last_code_end_col: u32 = 0;
    let mut last_code_end_byte: usize = 0;
    let mut byte_offset: usize = 0;

    for (line_idx, raw_line) in source.split('\n').enumerate() {
        let line_start_byte = byte_offset;
        byte_offset += raw_line.len() + 1;
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let line_no = line_idx as u32;
        let starts_in_logical_cont = in_triple.is_some() || prev_continued || paren_depth > 0;

        // Indentation check runs only at the start of a new physical top-level logical line.
        if !starts_in_logical_cont {
            let mut ws_bytes = 0usize;
            let mut has_space = false;
            let mut has_tab = false;
            let mut col_width = 0usize;
            for &b in line.as_bytes() {
                match b {
                    b' ' => {
                        has_space = true;
                        col_width += 1;
                        ws_bytes += 1;
                    }
                    b'\t' => {
                        has_tab = true;
                        col_width += 8 - (col_width % 8);
                        ws_bytes += 1;
                    }
                    _ => break,
                }
            }
            let rest = line.get(ws_bytes..).unwrap_or("");
            if rest.is_empty() || rest.starts_with('#') {
                prev_continued = false;
                continue;
            }

            let rest_chars = rest.chars().count() as u32;
            let ws_chars = line.get(..ws_bytes).map_or(0, |s| s.chars().count()) as u32;
            let highlight_end_col = ws_chars + rest_chars.min(24).max(1);
            let highlight_end_byte = (line_start_byte + line.len()).min(source.len());

            // E101: TabError (mixed tabs/spaces on one line, or switching style inside file).
            let line_style = match (has_space, has_tab) {
                (true, true) => Some(IndentStyle::Mixed),
                (true, false) => Some(IndentStyle::Spaces),
                (false, true) => Some(IndentStyle::Tabs),
                (false, false) => None,
            };
            if let Some(style) = line_style {
                if style == IndentStyle::Mixed {
                    push_diag(
                        diagnostics,
                        ctx,
                        line_no,
                        0,
                        line_no,
                        highlight_end_col,
                        line_start_byte,
                        highlight_end_byte,
                        DiagnosticSeverity::Error,
                        "E101",
                        "TabError: inconsistent use of tabs and spaces in indentation".to_owned(),
                    );
                } else {
                    match block_style {
                        None => block_style = Some(style),
                        Some(IndentStyle::Mixed) => {}
                        Some(expected) if expected != style => {
                            push_diag(
                                diagnostics,
                                ctx,
                                line_no,
                                0,
                                line_no,
                                highlight_end_col,
                                line_start_byte,
                                highlight_end_byte,
                                DiagnosticSeverity::Error,
                                "E101",
                                "TabError: inconsistent use of tabs and spaces in indentation"
                                    .to_owned(),
                            );
                        }
                        Some(_) => {}
                    }
                }
            }

            let top = *indent_stack.last().unwrap_or(&0);
            if let Some(header_line) = expect_indent.take() {
                if col_width > top {
                    indent_stack.push(col_width);
                } else {
                    push_diag(
                        diagnostics,
                        ctx,
                        line_no,
                        0,
                        line_no,
                        highlight_end_col,
                        line_start_byte,
                        highlight_end_byte,
                        DiagnosticSeverity::Error,
                        "E102",
                        format!(
                            "IndentationError: expected an indented block after statement on line {}",
                            header_line + 1
                        ),
                    );
                    if col_width < top {
                        while indent_stack.len() > 1
                            && *indent_stack.last().unwrap_or(&0) > col_width
                        {
                            indent_stack.pop();
                        }
                        if *indent_stack.last().unwrap_or(&0) != col_width {
                            push_diag(
                                diagnostics,
                                ctx,
                                line_no,
                                0,
                                line_no,
                                highlight_end_col,
                                line_start_byte,
                                highlight_end_byte,
                                DiagnosticSeverity::Error,
                                "E104",
                                "IndentationError: unindent does not match any outer indentation level".to_owned(),
                            );
                        }
                    }
                }
            } else if col_width > top {
                push_diag(
                    diagnostics,
                    ctx,
                    line_no,
                    0,
                    line_no,
                    highlight_end_col,
                    line_start_byte,
                    highlight_end_byte,
                    DiagnosticSeverity::Error,
                    "E103",
                    "IndentationError: unexpected indent".to_owned(),
                );
            } else if col_width < top {
                while indent_stack.len() > 1 && *indent_stack.last().unwrap_or(&0) > col_width {
                    indent_stack.pop();
                }
                if *indent_stack.last().unwrap_or(&0) != col_width {
                    push_diag(
                        diagnostics,
                        ctx,
                        line_no,
                        0,
                        line_no,
                        highlight_end_col,
                        line_start_byte,
                        highlight_end_byte,
                        DiagnosticSeverity::Error,
                        "E104",
                        "IndentationError: unindent does not match any outer indentation level"
                            .to_owned(),
                    );
                }
            }

            logical_is_header = starts_with_compound_header(rest);
            last_code_char = None;
        }

        // Scan code tokens on this physical line using Unicode char boundaries (safe for UTF-8).
        let mut chars = line.char_indices().peekable();
        let mut char_col: u32 = 0;
        let mut ends_with_backslash = false;

        while let Some((idx, ch)) = chars.next() {
            char_col += 1;
            let char_end = idx + ch.len_utf8();

            if let Some((quote, is_raw)) = in_triple {
                if !is_raw && ch == '\\' {
                    if chars.next().is_some() {
                        char_col += 1;
                    }
                    continue;
                }
                if ch == quote
                    && line.get(idx..).is_some_and(|rest| {
                        let mut q = rest.chars();
                        q.next() == Some(quote)
                            && q.next() == Some(quote)
                            && q.next() == Some(quote)
                    })
                {
                    in_triple = None;
                    let _ = chars.next();
                    let _ = chars.next();
                    char_col += 2;
                    last_code_char = Some(quote);
                    last_code_line = line_no;
                    last_code_end_col = char_col;
                    last_code_end_byte = line_start_byte + idx + 3;
                    continue;
                }
                continue;
            }

            match ch {
                '#' => break,
                ' ' | '\t' => {}
                '\\' => {
                    let after = line.get(char_end..).unwrap_or("").trim_start();
                    if after.is_empty() {
                        ends_with_backslash = true;
                        break;
                    }
                }
                '\'' | '"' => {
                    let quote = ch;
                    let is_raw = has_raw_string_prefix(line.as_bytes(), idx);
                    let is_triple = line.get(idx..).is_some_and(|rest| {
                        let mut q = rest.chars();
                        q.next() == Some(quote)
                            && q.next() == Some(quote)
                            && q.next() == Some(quote)
                    });
                    if is_triple {
                        in_triple = Some((quote, is_raw));
                        let _ = chars.next();
                        let _ = chars.next();
                        char_col += 2;
                    } else {
                        let mut end_byte = char_end;
                        while let Some((sidx, sc)) = chars.next() {
                            char_col += 1;
                            end_byte = sidx + sc.len_utf8();
                            if !is_raw && sc == '\\' {
                                if let Some((eidx, ec)) = chars.next() {
                                    char_col += 1;
                                    end_byte = eidx + ec.len_utf8();
                                }
                                continue;
                            }
                            if sc == quote {
                                break;
                            }
                        }
                        last_code_char = Some(quote);
                        last_code_line = line_no;
                        last_code_end_col = char_col;
                        last_code_end_byte = line_start_byte + end_byte;
                    }
                    ends_with_backslash = false;
                }
                '(' | '[' | '{' => {
                    paren_depth += 1;
                    last_code_char = Some(ch);
                    last_code_line = line_no;
                    last_code_end_col = char_col;
                    last_code_end_byte = line_start_byte + char_end;
                    ends_with_backslash = false;
                }
                ')' | ']' | '}' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    last_code_char = Some(ch);
                    last_code_line = line_no;
                    last_code_end_col = char_col;
                    last_code_end_byte = line_start_byte + char_end;
                    ends_with_backslash = false;
                }
                _ => {
                    last_code_char = Some(ch);
                    last_code_line = line_no;
                    last_code_end_col = char_col;
                    last_code_end_byte = line_start_byte + char_end;
                    ends_with_backslash = false;
                }
            }
        }

        prev_continued = ends_with_backslash && in_triple.is_none();
        if in_triple.is_none() && paren_depth == 0 && !prev_continued {
            if logical_is_header && last_code_char == Some(':') {
                expect_indent = Some(last_code_line);
            }
            logical_is_header = false;
            last_code_char = None;
        }
    }

    // Dangling block header at EOF (e.g. `def p():\n`).
    if let Some(header_line) = expect_indent {
        let col = last_code_end_col.saturating_sub(1);
        push_diag(
            diagnostics,
            ctx,
            header_line,
            col,
            header_line,
            last_code_end_col.max(col + 1),
            last_code_end_byte.saturating_sub(1),
            last_code_end_byte,
            DiagnosticSeverity::Error,
            "E102",
            format!(
                "IndentationError: expected an indented block after statement on line {}",
                header_line + 1
            ),
        );
    }
}

fn starts_with_compound_header(trimmed: &str) -> bool {
    let first = trimmed
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    matches!(
        first,
        "def"
            | "async"
            | "class"
            | "if"
            | "elif"
            | "else"
            | "for"
            | "while"
            | "try"
            | "except"
            | "finally"
            | "with"
            | "match"
            | "case"
    )
}

// ============================================================================
// Layer C: Scope-Aware Semantic & Static Inspections
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    Module,
    Class,
    Function { is_async: bool },
    Comprehension,
    Lambda,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BindingKind {
    Import,
    Function,
    Class,
    Parameter,
    Variable,
    LoopOrTarget,
}

#[derive(Clone)]
struct Binding {
    line: u32,
    col: u32,
    end_line: u32,
    end_col: u32,
    start_byte: usize,
    end_byte: usize,
    kind: BindingKind,
    used: bool,
    suppress_unused: bool,
}

struct Scope {
    parent: Option<usize>,
    kind: ScopeKind,
    bindings: HashMap<String, Binding>,
    globals: HashSet<String>,
    nonlocals: HashSet<String>,
}

#[derive(Clone)]
struct FuncArity {
    min_pos: usize,
    max_pos: usize,
    kw_only_required: HashSet<String>,
    all_params: HashSet<String>,
}

struct SemanticChecker<'a> {
    doc: &'a ParsedDocument,
    ctx: &'a DiagnosticsContext<'a>,
    noqa: &'a [NoqaLine],
    out: &'a mut Vec<Diagnostic>,
    scopes: Vec<Scope>,
    has_star_import: bool,
    has_future_annotations: bool,
    all_exports: HashSet<String>,
    top_funcs: HashMap<String, FuncArity>,
}

fn collect_layer_c_semantic(
    doc: &ParsedDocument,
    ctx: &DiagnosticsContext<'_>,
    noqa: &[NoqaLine],
    out: &mut Vec<Diagnostic>,
) {
    let root = doc.root_node();
    let mut checker = SemanticChecker {
        doc,
        ctx,
        noqa,
        out,
        scopes: vec![Scope {
            parent: None,
            kind: ScopeKind::Module,
            bindings: HashMap::new(),
            globals: HashSet::new(),
            nonlocals: HashSet::new(),
        }],
        has_star_import: false,
        has_future_annotations: false,
        all_exports: HashSet::new(),
        top_funcs: HashMap::new(),
    };

    // Pass 1: Pre-collect module-level symbols so forward references inside functions work cleanly.
    checker.precollect_module(root);

    // Pass 2: Full scope-aware walk.
    checker.visit_block(root, 0, false, false, false);

    // Emit unused import (`W201`) and unused local variable (`W202`) warnings.
    checker.emit_unused_warnings();
}

impl<'a> SemanticChecker<'a> {
    fn precollect_module(&mut self, root: Node<'_>) {
        let mut cursor = root.walk();
        for child in root.named_children(&mut cursor) {
            self.precollect_stmt(child, 0, false, false);
        }
    }

    fn precollect_stmt(
        &mut self,
        node: Node<'_>,
        scope_id: usize,
        in_try: bool,
        in_type_checking: bool,
    ) {
        match node.kind() {
            "decorated_definition" => {
                if let Some(def) = node.child_by_field_name("definition") {
                    self.precollect_stmt(def, scope_id, in_try, in_type_checking);
                }
            }
            "function_definition" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = self.doc.node_text(name_node).to_owned();
                    self.bind(scope_id, &name, name_node, BindingKind::Function, true);
                    if scope_id == 0 {
                        let is_decorated = node
                            .parent()
                            .is_some_and(|p| p.kind() == "decorated_definition");
                        if !is_decorated {
                            if let Some(arity) = extract_func_arity(self.doc, node) {
                                self.top_funcs.insert(name, arity);
                            }
                        }
                    }
                }
            }
            "class_definition" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = self.doc.node_text(name_node).to_owned();
                    self.bind(scope_id, &name, name_node, BindingKind::Class, true);
                }
            }
            "import_statement" => {
                self.bind_import_stmt(node, scope_id, in_try || in_type_checking);
            }
            "import_from_statement" => {
                self.bind_import_from_stmt(node, scope_id, in_try || in_type_checking);
            }
            "expression_statement" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "assignment" {
                        if let Some(left) = child.child_by_field_name("left") {
                            let left_text = self.doc.node_text(left).trim();
                            if scope_id == 0 && left_text == "__all__" {
                                if let Some(right) = child.child_by_field_name("right") {
                                    self.collect_all_exports(right);
                                }
                            }
                            self.bind_target(left, scope_id, BindingKind::Variable, true);
                        }
                    }
                }
            }
            "if_statement" => {
                let is_tc = node
                    .child_by_field_name("condition")
                    .is_some_and(|c| self.is_type_checking_expr(c));
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "block" {
                        let mut bc = child.walk();
                        for stmt in child.named_children(&mut bc) {
                            self.precollect_stmt(stmt, scope_id, in_try, in_type_checking || is_tc);
                        }
                    } else if matches!(child.kind(), "elif_clause" | "else_clause") {
                        if let Some(body) = child.child_by_field_name("consequence") {
                            let mut bc = body.walk();
                            for stmt in body.named_children(&mut bc) {
                                self.precollect_stmt(stmt, scope_id, in_try, in_type_checking);
                            }
                        } else if let Some(body) = child.child_by_field_name("body") {
                            let mut bc = body.walk();
                            for stmt in body.named_children(&mut bc) {
                                self.precollect_stmt(stmt, scope_id, in_try, in_type_checking);
                            }
                        }
                    }
                }
            }
            "try_statement" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "block" {
                        let mut bc = child.walk();
                        for stmt in child.named_children(&mut bc) {
                            self.precollect_stmt(stmt, scope_id, true, in_type_checking);
                        }
                    } else if matches!(
                        child.kind(),
                        "except_clause" | "else_clause" | "finally_clause"
                    ) {
                        let mut cc = child.walk();
                        for sub in child.named_children(&mut cc) {
                            if sub.kind() == "block" {
                                let mut bc = sub.walk();
                                for stmt in sub.named_children(&mut bc) {
                                    self.precollect_stmt(stmt, scope_id, true, in_type_checking);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn precollect_function_locals(&mut self, body: Node<'_>, scope_id: usize) {
        let mut stack = vec![body];
        while let Some(node) = stack.pop() {
            match node.kind() {
                "function_definition" | "class_definition" | "lambda" => {
                    if let Some(name_node) = node.child_by_field_name("name") {
                        let name = self.doc.node_text(name_node).to_owned();
                        self.bind(scope_id, &name, name_node, BindingKind::Function, true);
                    }
                    continue;
                }
                "global_statement" => {
                    let mut cursor = node.walk();
                    for child in node.named_children(&mut cursor) {
                        if child.kind() == "identifier" {
                            let name = self.doc.node_text(child).to_owned();
                            self.scopes[scope_id].globals.insert(name);
                        }
                    }
                    continue;
                }
                "nonlocal_statement" => {
                    let mut cursor = node.walk();
                    for child in node.named_children(&mut cursor) {
                        if child.kind() == "identifier" {
                            let name = self.doc.node_text(child).to_owned();
                            self.scopes[scope_id].nonlocals.insert(name);
                        }
                    }
                    continue;
                }
                "expression_statement" => {
                    let mut cursor = node.walk();
                    for child in node.named_children(&mut cursor) {
                        if child.kind() == "assignment" {
                            if let Some(left) = child.child_by_field_name("left") {
                                self.precollect_local_target(left, scope_id);
                            }
                        }
                    }
                    continue;
                }
                _ => {
                    let mut cursor = node.walk();
                    for child in node.named_children(&mut cursor) {
                        stack.push(child);
                    }
                }
            }
        }
    }

    fn precollect_local_target(&mut self, target: Node<'_>, scope_id: usize) {
        match target.kind() {
            "identifier" => {
                let name = self.doc.node_text(target).to_owned();
                self.bind(scope_id, &name, target, BindingKind::Variable, false);
            }
            "pattern_list" | "tuple_pattern" | "list_pattern" | "tuple" | "list"
            | "parenthesized_expression" | "list_splat_pattern" | "list_splat" => {
                let mut cursor = target.walk();
                for child in target.named_children(&mut cursor) {
                    self.precollect_local_target(child, scope_id);
                }
            }
            _ => {}
        }
    }

    fn is_type_checking_expr(&self, node: Node<'_>) -> bool {
        let t = self.doc.node_text(node).trim();
        t == "TYPE_CHECKING" || t.ends_with(".TYPE_CHECKING")
    }

    fn collect_all_exports(&mut self, node: Node<'_>) {
        if !matches!(node.kind(), "list" | "tuple" | "set") {
            return;
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if child.kind() == "string" {
                let raw = self.doc.node_text(child).trim();
                let inner = raw
                    .trim_start_matches(|c: char| matches!(c, 'r' | 'R' | 'u' | 'U'))
                    .trim_matches(|c: char| c == '"' || c == '\'');
                if !inner.is_empty() {
                    self.all_exports.insert(inner.to_owned());
                }
            }
        }
    }

    fn push_scope(&mut self, parent: usize, kind: ScopeKind) -> usize {
        let id = self.scopes.len();
        self.scopes.push(Scope {
            parent: Some(parent),
            kind,
            bindings: HashMap::new(),
            globals: HashSet::new(),
            nonlocals: HashSet::new(),
        });
        id
    }

    fn bind(
        &mut self,
        scope_id: usize,
        name: &str,
        node: Node<'_>,
        kind: BindingKind,
        suppress_unused: bool,
    ) {
        if name.is_empty() || name == "ERROR" {
            return;
        }
        if self.scopes[scope_id].globals.contains(name)
            || self.scopes[scope_id].nonlocals.contains(name)
        {
            return;
        }
        let start_byte = node.start_byte().min(self.doc.source().len());
        let end_byte = node.end_byte().min(self.doc.source().len()).max(start_byte);
        let (line, col) = self.doc.byte_to_line_col(start_byte);
        let (end_line, end_col) = self.doc.byte_to_line_col(end_byte);
        let is_underscore = name == "_" || name.starts_with('_');
        let existing_used = self.scopes[scope_id]
            .bindings
            .get(name)
            .is_some_and(|b| b.used);
        if !self.scopes[scope_id].bindings.contains_key(name) {
            self.scopes[scope_id].bindings.insert(
                name.to_owned(),
                Binding {
                    line,
                    col,
                    end_line,
                    end_col,
                    start_byte,
                    end_byte,
                    kind,
                    used: existing_used,
                    suppress_unused: suppress_unused || is_underscore,
                },
            );
        } else if !suppress_unused {
            if let Some(b) = self.scopes[scope_id].bindings.get_mut(name) {
                if kind == BindingKind::Variable && b.kind == BindingKind::Variable {
                    // keep first binding location
                }
            }
        }
    }

    fn bind_target(
        &mut self,
        target: Node<'_>,
        scope_id: usize,
        kind: BindingKind,
        suppress_unused: bool,
    ) {
        match target.kind() {
            "identifier" => {
                let name = self.doc.node_text(target).to_owned();
                self.bind(scope_id, &name, target, kind, suppress_unused);
            }
            "pattern_list" | "tuple_pattern" | "list_pattern" | "tuple" | "list"
            | "parenthesized_expression" => {
                let mut cursor = target.walk();
                for child in target.named_children(&mut cursor) {
                    self.bind_target(child, scope_id, kind, suppress_unused);
                }
            }
            "list_splat_pattern" | "list_splat" => {
                let mut cursor = target.walk();
                for child in target.named_children(&mut cursor) {
                    self.bind_target(child, scope_id, kind, suppress_unused);
                }
            }
            "attribute" => {
                if let Some(obj) = target.child_by_field_name("object") {
                    self.visit_expr(obj, scope_id, false);
                }
            }
            "subscript" => {
                if let Some(val) = target.child_by_field_name("value") {
                    self.visit_expr(val, scope_id, false);
                }
                if let Some(sub) = target.child_by_field_name("subscript") {
                    self.visit_expr(sub, scope_id, false);
                }
            }
            _ => {}
        }
    }

    fn bind_import_stmt(&mut self, node: Node<'_>, scope_id: usize, suppress_unused: bool) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            match child.kind() {
                "dotted_name" => {
                    let full = self.doc.node_text(child).trim();
                    let top = full.split('.').next().unwrap_or(full);
                    if !top.is_empty() {
                        self.bind(scope_id, top, child, BindingKind::Import, suppress_unused);
                    }
                }
                "aliased_import" => {
                    if let Some(alias) = child.child_by_field_name("alias") {
                        let name = self.doc.node_text(alias).trim().to_owned();
                        self.bind(scope_id, &name, alias, BindingKind::Import, suppress_unused);
                    }
                }
                _ => {}
            }
        }
    }

    fn bind_import_from_stmt(&mut self, node: Node<'_>, scope_id: usize, suppress_unused: bool) {
        let module_name = extract_import_from_module(self.doc, node);
        if module_name.0 == 0 && module_name.1 == "__future__" {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if self.doc.node_text(child).trim() == "annotations" {
                    self.has_future_annotations = true;
                }
            }
            return;
        }
        let mut cursor = node.walk();
        let mut saw_import_kw = false;
        for child in node.children(&mut cursor) {
            if child.kind() == "import" {
                saw_import_kw = true;
                continue;
            }
            if !saw_import_kw {
                continue;
            }
            match child.kind() {
                "wildcard_import" => {
                    self.has_star_import = true;
                }
                "dotted_name" => {
                    let name = self.doc.node_text(child).trim().to_owned();
                    self.bind(scope_id, &name, child, BindingKind::Import, suppress_unused);
                }
                "aliased_import" => {
                    if let Some(alias) = child.child_by_field_name("alias") {
                        let name = self.doc.node_text(alias).trim().to_owned();
                        self.bind(scope_id, &name, alias, BindingKind::Import, suppress_unused);
                    }
                }
                _ => {}
            }
        }
    }

    fn resolve_name(&mut self, name: &str, scope_id: usize) -> bool {
        let mut cur = Some(scope_id);
        let starting_is_class = self.scopes[scope_id].kind == ScopeKind::Class;
        let mut first = true;
        while let Some(sid) = cur {
            let scope_kind = self.scopes[sid].kind;
            // Python rule: methods/nested functions/comprehensions do NOT see enclosing class body.
            let can_search = if scope_kind == ScopeKind::Class {
                first && starting_is_class
            } else {
                true
            };
            if can_search {
                if let Some(binding) = self.scopes[sid].bindings.get_mut(name) {
                    binding.used = true;
                    return true;
                }
            }
            first = false;
            cur = self.scopes[sid].parent;
        }
        PYTHON_BUILTINS.contains(&name)
    }

    fn enclosing_function(&self, scope_id: usize) -> Option<ScopeKind> {
        let mut cur = Some(scope_id);
        while let Some(sid) = cur {
            match self.scopes[sid].kind {
                k @ ScopeKind::Function { .. } => return Some(k),
                ScopeKind::Module | ScopeKind::Class => return None,
                ScopeKind::Comprehension | ScopeKind::Lambda => cur = self.scopes[sid].parent,
            }
        }
        None
    }

    fn in_async_function(&self, scope_id: usize) -> bool {
        matches!(
            self.enclosing_function(scope_id),
            Some(ScopeKind::Function { is_async: true })
        )
    }

    fn in_any_function(&self, scope_id: usize) -> bool {
        matches!(
            self.enclosing_function(scope_id),
            Some(ScopeKind::Function { .. })
        )
    }

    fn visit_block(
        &mut self,
        block: Node<'_>,
        scope_id: usize,
        in_loop: bool,
        in_try: bool,
        in_type_checking: bool,
    ) {
        let mut cursor = block.walk();
        let mut unreachable_reported = false;
        let mut terminated = false;

        for stmt in block.named_children(&mut cursor) {
            if stmt.is_error() || stmt.is_missing() || stmt.kind() == "comment" {
                continue;
            }
            if terminated && !unreachable_reported {
                let (line, _) = self.doc.byte_to_line_col(stmt.start_byte());
                if !is_suppressed(self.noqa, line, "W203") {
                    push_node_diag(
                        self.out,
                        self.doc,
                        self.ctx,
                        stmt,
                        DiagnosticSeverity::Warning,
                        "W203",
                        "Unreachable code detected".to_owned(),
                    );
                }
                unreachable_reported = true;
            }
            self.visit_stmt(stmt, scope_id, in_loop, in_try, in_type_checking);
            if matches!(
                stmt.kind(),
                "return_statement" | "raise_statement" | "break_statement" | "continue_statement"
            ) {
                terminated = true;
            }
        }
    }

    fn visit_stmt(
        &mut self,
        node: Node<'_>,
        scope_id: usize,
        in_loop: bool,
        in_try: bool,
        in_type_checking: bool,
    ) {
        if node.is_error() || node.is_missing() {
            return;
        }
        match node.kind() {
            "decorated_definition" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "decorator" {
                        let mut dc = child.walk();
                        for expr in child.named_children(&mut dc) {
                            self.visit_expr(expr, scope_id, in_type_checking);
                        }
                    } else {
                        self.visit_stmt(child, scope_id, in_loop, in_try, in_type_checking);
                    }
                }
            }
            "function_definition" => {
                self.visit_function(node, scope_id, in_type_checking);
            }
            "class_definition" => {
                self.visit_class(node, scope_id, in_type_checking);
            }
            "import_statement" => {
                if !in_try && !in_type_checking {
                    self.check_import_stmt_unresolved(node);
                }
                if scope_id != 0 {
                    self.bind_import_stmt(node, scope_id, in_try || in_type_checking);
                }
            }
            "import_from_statement" => {
                if !in_try && !in_type_checking {
                    self.check_import_from_unresolved(node);
                }
                if scope_id != 0 {
                    self.bind_import_from_stmt(node, scope_id, in_try || in_type_checking);
                }
            }
            "expression_statement" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match child.kind() {
                        "assignment" => self.visit_assignment(child, scope_id, in_type_checking),
                        "augmented_assignment" => {
                            if let Some(left) = child.child_by_field_name("left") {
                                self.visit_expr(left, scope_id, in_type_checking);
                            }
                            if let Some(right) = child.child_by_field_name("right") {
                                self.visit_expr(right, scope_id, in_type_checking);
                            }
                        }
                        other if other == "string" => {}
                        _ => self.visit_expr(child, scope_id, in_type_checking),
                    }
                }
            }
            "return_statement" => {
                if !self.in_any_function(scope_id) {
                    push_node_diag(
                        self.out,
                        self.doc,
                        self.ctx,
                        node,
                        DiagnosticSeverity::Error,
                        "E203",
                        "SyntaxError: 'return' outside function".to_owned(),
                    );
                }
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    self.visit_expr(child, scope_id, in_type_checking);
                }
            }
            "break_statement" => {
                if !in_loop {
                    push_node_diag(
                        self.out,
                        self.doc,
                        self.ctx,
                        node,
                        DiagnosticSeverity::Error,
                        "E203",
                        "SyntaxError: 'break' outside loop".to_owned(),
                    );
                }
            }
            "continue_statement" => {
                if !in_loop {
                    push_node_diag(
                        self.out,
                        self.doc,
                        self.ctx,
                        node,
                        DiagnosticSeverity::Error,
                        "E203",
                        "SyntaxError: 'continue' not properly in loop".to_owned(),
                    );
                }
            }
            "raise_statement" | "assert_statement" | "delete_statement" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    self.visit_expr(child, scope_id, in_type_checking);
                }
            }
            "if_statement" => {
                let is_tc = node
                    .child_by_field_name("condition")
                    .is_some_and(|c| self.is_type_checking_expr(c));
                if let Some(cond) = node.child_by_field_name("condition") {
                    self.visit_expr(cond, scope_id, in_type_checking);
                }
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match child.kind() {
                        "block" => {
                            self.visit_block(
                                child,
                                scope_id,
                                in_loop,
                                in_try,
                                in_type_checking || is_tc,
                            );
                        }
                        "elif_clause" => {
                            if let Some(c) = child.child_by_field_name("condition") {
                                self.visit_expr(c, scope_id, in_type_checking);
                            }
                            if let Some(b) = child.child_by_field_name("consequence") {
                                self.visit_block(b, scope_id, in_loop, in_try, in_type_checking);
                            }
                        }
                        "else_clause" => {
                            if let Some(b) = child.child_by_field_name("body") {
                                self.visit_block(b, scope_id, in_loop, in_try, in_type_checking);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "for_statement" => {
                let is_async = has_child_kind(node, "async");
                if is_async && !self.in_async_function(scope_id) {
                    push_node_diag(
                        self.out,
                        self.doc,
                        self.ctx,
                        node,
                        DiagnosticSeverity::Error,
                        "E203",
                        "SyntaxError: 'async for' outside async function".to_owned(),
                    );
                }
                if let Some(right) = node.child_by_field_name("right") {
                    self.visit_expr(right, scope_id, in_type_checking);
                }
                if let Some(left) = node.child_by_field_name("left") {
                    self.bind_target(left, scope_id, BindingKind::LoopOrTarget, true);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit_block(body, scope_id, true, in_try, in_type_checking);
                }
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "else_clause" {
                        if let Some(b) = child.child_by_field_name("body") {
                            self.visit_block(b, scope_id, in_loop, in_try, in_type_checking);
                        }
                    }
                }
            }
            "while_statement" => {
                if let Some(cond) = node.child_by_field_name("condition") {
                    self.visit_expr(cond, scope_id, in_type_checking);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit_block(body, scope_id, true, in_try, in_type_checking);
                }
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "else_clause" {
                        if let Some(b) = child.child_by_field_name("body") {
                            self.visit_block(b, scope_id, in_loop, in_try, in_type_checking);
                        }
                    }
                }
            }
            "with_statement" => {
                let is_async = has_child_kind(node, "async");
                if is_async && !self.in_async_function(scope_id) {
                    push_node_diag(
                        self.out,
                        self.doc,
                        self.ctx,
                        node,
                        DiagnosticSeverity::Error,
                        "E203",
                        "SyntaxError: 'async with' outside async function".to_owned(),
                    );
                }
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "with_clause" {
                        let mut wc = child.walk();
                        for item in child.named_children(&mut wc) {
                            if item.kind() == "with_item" {
                                if let Some(val) = item.child_by_field_name("value") {
                                    if val.kind() == "as_pattern" {
                                        let mut ac = val.walk();
                                        for sub in val.named_children(&mut ac) {
                                            if sub.kind() == "as_pattern_target" {
                                                self.bind_target(
                                                    sub,
                                                    scope_id,
                                                    BindingKind::LoopOrTarget,
                                                    true,
                                                );
                                                let mut tc = sub.walk();
                                                for t in sub.named_children(&mut tc) {
                                                    self.bind_target(
                                                        t,
                                                        scope_id,
                                                        BindingKind::LoopOrTarget,
                                                        true,
                                                    );
                                                }
                                            } else {
                                                self.visit_expr(sub, scope_id, in_type_checking);
                                            }
                                        }
                                    } else {
                                        self.visit_expr(val, scope_id, in_type_checking);
                                    }
                                }
                            }
                        }
                    } else if child.kind() == "block" {
                        self.visit_block(child, scope_id, in_loop, in_try, in_type_checking);
                    }
                }
            }
            "try_statement" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match child.kind() {
                        "block" => {
                            self.visit_block(child, scope_id, in_loop, true, in_type_checking);
                        }
                        "except_clause" | "except_group_clause" => {
                            let is_bare = child.kind() == "except_clause"
                                && !child.named_children(&mut child.walk()).any(|c| {
                                    c.kind() != "block" && c.kind() != "comment"
                                });
                            if is_bare {
                                let (line, _) = self.doc.byte_to_line_col(child.start_byte());
                                if !is_suppressed(self.noqa, line, "W205") {
                                    push_node_diag(
                                        self.out,
                                        self.doc,
                                        self.ctx,
                                        child,
                                        DiagnosticSeverity::Warning,
                                        "W205",
                                        "Bare 'except:' catches BaseException; specify an exception type".to_owned(),
                                    );
                                }
                            }
                            let mut saw_as = false;
                            let mut ec = child.walk();
                            for sub in child.children(&mut ec) {
                                if sub.kind() == "as" {
                                    saw_as = true;
                                    continue;
                                }
                                if sub.kind() == "block" {
                                    self.visit_block(
                                        sub,
                                        scope_id,
                                        in_loop,
                                        in_try,
                                        in_type_checking,
                                    );
                                } else if saw_as && sub.kind() == "identifier" {
                                    let name = self.doc.node_text(sub).to_owned();
                                    self.bind(scope_id, &name, sub, BindingKind::LoopOrTarget, true);
                                    saw_as = false;
                                } else if sub.is_named() && sub.kind() != "comment" {
                                    if sub.kind() == "as_pattern" {
                                        if let Some(expr) = sub.named_child(0) {
                                            self.visit_expr(expr, scope_id, in_type_checking);
                                        }
                                        if let Some(alias) = sub.child_by_field_name("alias") {
                                            self.bind_target(
                                                alias,
                                                scope_id,
                                                BindingKind::LoopOrTarget,
                                                true,
                                            );
                                            let mut tc = alias.walk();
                                            for t in alias.named_children(&mut tc) {
                                                self.bind_target(
                                                    t,
                                                    scope_id,
                                                    BindingKind::LoopOrTarget,
                                                    true,
                                                );
                                            }
                                        }
                                    } else {
                                        self.visit_expr(sub, scope_id, in_type_checking);
                                    }
                                }
                            }
                        }
                        "else_clause" | "finally_clause" => {
                            if let Some(b) = child.child_by_field_name("body") {
                                self.visit_block(b, scope_id, in_loop, in_try, in_type_checking);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "match_statement" => {
                if let Some(subject) = node.child_by_field_name("subject") {
                    self.visit_expr(subject, scope_id, in_type_checking);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    let mut bc = body.walk();
                    for case in body.named_children(&mut bc) {
                        if case.kind() == "case_clause" {
                            let mut cc = case.walk();
                            for sub in case.named_children(&mut cc) {
                                match sub.kind() {
                                    "case_pattern" => self.visit_case_pattern(sub, scope_id),
                                    "if_clause" => {
                                        let mut ic = sub.walk();
                                        for e in sub.named_children(&mut ic) {
                                            self.visit_expr(e, scope_id, in_type_checking);
                                        }
                                    }
                                    "block" => self.visit_block(
                                        sub,
                                        scope_id,
                                        in_loop,
                                        in_try,
                                        in_type_checking,
                                    ),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn visit_case_pattern(&mut self, node: Node<'_>, scope_id: usize) {
        match node.kind() {
            "dotted_name" => {
                let text = self.doc.node_text(node).trim();
                if text != "_" && !text.contains('.') {
                    self.bind(scope_id, text, node, BindingKind::LoopOrTarget, true);
                }
            }
            "as_pattern" => {
                let mut cursor = node.walk();
                let children: Vec<_> = node.named_children(&mut cursor).collect();
                if let Some(inner) = children.first() {
                    self.visit_case_pattern(*inner, scope_id);
                }
                if let Some(alias) = children.last().filter(|_| children.len() >= 2) {
                    if alias.kind() == "identifier" {
                        let name = self.doc.node_text(*alias).to_owned();
                        if name != "_" {
                            self.bind(scope_id, &name, *alias, BindingKind::LoopOrTarget, true);
                        }
                    }
                }
            }
            "class_pattern" => {
                let mut cursor = node.walk();
                for (i, child) in node.named_children(&mut cursor).enumerate() {
                    if i == 0 {
                        // Class name in `case Point(x, y):` is a reference, not a binding.
                        self.visit_expr(child, scope_id, false);
                    } else {
                        self.visit_case_pattern(child, scope_id);
                    }
                }
            }
            "keyword_pattern" => {
                if let Some(val) = node.named_child(1) {
                    self.visit_case_pattern(val, scope_id);
                }
            }
            "dict_pattern" | "key_value_pattern" => {
                if node.kind() == "key_value_pattern" {
                    if let Some(key) = node.named_child(0) {
                        self.visit_expr(key, scope_id, false);
                    }
                    if let Some(val) = node.named_child(1) {
                        self.visit_case_pattern(val, scope_id);
                    }
                } else {
                    let mut cursor = node.walk();
                    for child in node.named_children(&mut cursor) {
                        self.visit_case_pattern(child, scope_id);
                    }
                }
            }
            "splat_pattern" => {
                if let Some(id) = node.named_child(0) {
                    if id.kind() == "identifier" {
                        let name = self.doc.node_text(id).to_owned();
                        if name != "_" {
                            self.bind(scope_id, &name, id, BindingKind::LoopOrTarget, true);
                        }
                    }
                }
            }
            "case_pattern" | "union_pattern" | "list_pattern" | "tuple_pattern" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    self.visit_case_pattern(child, scope_id);
                }
            }
            "identifier" => {
                let name = self.doc.node_text(node).to_owned();
                if name != "_" {
                    self.bind(scope_id, &name, node, BindingKind::LoopOrTarget, true);
                }
            }
            _ => {}
        }
    }

    fn visit_assignment(&mut self, node: Node<'_>, scope_id: usize, in_type_checking: bool) {
        if let Some(right) = node.child_by_field_name("right") {
            self.visit_expr(right, scope_id, in_type_checking);
        }
        if let Some(ty) = node.child_by_field_name("type") {
            if !self.has_future_annotations {
                self.visit_annotation(ty, scope_id);
            }
        }
        if let Some(left) = node.child_by_field_name("left") {
            let is_local_fn = matches!(
                self.scopes[scope_id].kind,
                ScopeKind::Function { .. }
            );
            let suppress = !is_local_fn || node.child_by_field_name("right").is_none();
            self.bind_target(left, scope_id, BindingKind::Variable, suppress);
        }
    }

    fn visit_function(&mut self, node: Node<'_>, parent_scope: usize, in_type_checking: bool) {
        let is_async = has_child_kind(node, "async");
        let fn_scope = self.push_scope(parent_scope, ScopeKind::Function { is_async });

        // Parameter defaults & annotations evaluate in `parent_scope`.
        if let Some(params) = node.child_by_field_name("parameters") {
            let mut seen_params: HashSet<String> = HashSet::new();
            let mut cursor = params.walk();
            for param in params.named_children(&mut cursor) {
                match param.kind() {
                    "identifier" => {
                        let name = self.doc.node_text(param).to_owned();
                        self.check_dup_param(&mut seen_params, &name, param);
                        self.bind(fn_scope, &name, param, BindingKind::Parameter, true);
                    }
                    "typed_parameter" => {
                        if let Some(ty) = param.child_by_field_name("type") {
                            if !self.has_future_annotations {
                                self.visit_annotation(ty, parent_scope);
                            }
                        }
                        if let Some(name_node) = find_param_identifier(param) {
                            let name = self.doc.node_text(name_node).to_owned();
                            self.check_dup_param(&mut seen_params, &name, name_node);
                            self.bind(fn_scope, &name, name_node, BindingKind::Parameter, true);
                        }
                    }
                    "default_parameter" | "typed_default_parameter" => {
                        if let Some(ty) = param.child_by_field_name("type") {
                            if !self.has_future_annotations {
                                self.visit_annotation(ty, parent_scope);
                            }
                        }
                        if let Some(val) = param.child_by_field_name("value") {
                            self.visit_expr(val, parent_scope, in_type_checking);
                            self.check_mutable_default(val);
                        }
                        if let Some(name_node) = param.child_by_field_name("name") {
                            let name = self.doc.node_text(name_node).to_owned();
                            self.check_dup_param(&mut seen_params, &name, name_node);
                            self.bind(fn_scope, &name, name_node, BindingKind::Parameter, true);
                        }
                    }
                    "list_splat_pattern" | "dictionary_splat_pattern" => {
                        if let Some(name_node) = find_param_identifier(param) {
                            let name = self.doc.node_text(name_node).to_owned();
                            self.check_dup_param(&mut seen_params, &name, name_node);
                            self.bind(fn_scope, &name, name_node, BindingKind::Parameter, true);
                        }
                    }
                    _ => {}
                }
            }
        }

        if let Some(ret_ty) = node.child_by_field_name("return_type") {
            if !self.has_future_annotations {
                self.visit_annotation(ret_ty, parent_scope);
            }
        }

        if let Some(body) = node.child_by_field_name("body") {
            self.precollect_function_locals(body, fn_scope);
            self.visit_block(body, fn_scope, false, false, in_type_checking);
        }
    }

    fn check_dup_param(&mut self, seen: &mut HashSet<String>, name: &str, node: Node<'_>) {
        if !name.is_empty() && !seen.insert(name.to_owned()) {
            push_node_diag(
                self.out,
                self.doc,
                self.ctx,
                node,
                DiagnosticSeverity::Error,
                "E201",
                format!("Duplicate parameter '{name}' in function definition"),
            );
        }
    }

    fn check_mutable_default(&mut self, val: Node<'_>) {
        let is_mutable = matches!(
            val.kind(),
            "list" | "dictionary" | "set" | "list_comprehension" | "dictionary_comprehension" | "set_comprehension"
        ) || (val.kind() == "call"
            && val
                .child_by_field_name("function")
                .is_some_and(|f| {
                    matches!(self.doc.node_text(f).trim(), "list" | "dict" | "set")
                })
            && val
                .child_by_field_name("arguments")
                .is_some_and(|a| a.named_child_count() == 0));

        if is_mutable {
            let (line, _) = self.doc.byte_to_line_col(val.start_byte());
            if !is_suppressed(self.noqa, line, "W204") {
                push_node_diag(
                    self.out,
                    self.doc,
                    self.ctx,
                    val,
                    DiagnosticSeverity::Warning,
                    "W204",
                    "Mutable default argument is shared across calls; use None instead".to_owned(),
                );
            }
        }
    }

    fn visit_class(&mut self, node: Node<'_>, parent_scope: usize, in_type_checking: bool) {
        if let Some(bases) = node.child_by_field_name("superclasses") {
            let mut cursor = bases.walk();
            for arg in bases.named_children(&mut cursor) {
                if arg.kind() == "keyword_argument" {
                    if let Some(v) = arg.child_by_field_name("value") {
                        self.visit_expr(v, parent_scope, in_type_checking);
                    }
                } else {
                    self.visit_expr(arg, parent_scope, in_type_checking);
                }
            }
        }

        let cls_scope = self.push_scope(parent_scope, ScopeKind::Class);
        if let Some(body) = node.child_by_field_name("body") {
            // Pre-bind class body defs so class methods/expressions see sibling class names.
            let mut cursor = body.walk();
            for stmt in body.named_children(&mut cursor) {
                self.precollect_stmt(stmt, cls_scope, false, in_type_checking);
            }
            self.visit_block(body, cls_scope, false, false, in_type_checking);
        }
    }

    fn visit_annotation(&mut self, node: Node<'_>, scope_id: usize) {
        if node.kind() == "string" {
            return;
        }
        if node.kind() == "identifier" {
            let name = self.doc.node_text(node);
            if !self.resolve_name(name, scope_id) && !self.has_star_import {
                // Skip type-annotation F821 when inside a class referencing itself? No, class isn't in scope yet in Python without quotes; still report.
                self.emit_undefined_name(node, name);
            }
            return;
        }
        if node.kind() == "attribute" {
            if let Some(obj) = node.child_by_field_name("object") {
                self.visit_annotation(obj, scope_id);
            }
            return;
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit_annotation(child, scope_id);
        }
    }

    fn visit_expr(&mut self, node: Node<'_>, scope_id: usize, in_type_checking: bool) {
        if node.is_error() || node.is_missing() {
            return;
        }
        match node.kind() {
            "identifier" => {
                let name = self.doc.node_text(node);
                if !self.resolve_name(name, scope_id) && !self.has_star_import && !in_type_checking {
                    self.emit_undefined_name(node, name);
                }
            }
            "attribute" => {
                if let Some(obj) = node.child_by_field_name("object") {
                    self.visit_expr(obj, scope_id, in_type_checking);
                }
            }
            "call" => {
                if let Some(func) = node.child_by_field_name("function") {
                    self.visit_expr(func, scope_id, in_type_checking);
                }
                if let Some(args) = node.child_by_field_name("arguments") {
                    let mut seen_kwargs: HashSet<String> = HashSet::new();
                    let mut pos_count = 0usize;
                    let mut kw_names: HashSet<String> = HashSet::new();
                    let mut has_unpack = false;

                    let mut cursor = args.walk();
                    for arg in args.named_children(&mut cursor) {
                        match arg.kind() {
                            "keyword_argument" => {
                                if let Some(name_node) = arg.child_by_field_name("name") {
                                    let kw = self.doc.node_text(name_node).to_owned();
                                    if !seen_kwargs.insert(kw.clone()) {
                                        push_node_diag(
                                            self.out,
                                            self.doc,
                                            self.ctx,
                                            name_node,
                                            DiagnosticSeverity::Error,
                                            "E202",
                                            format!("Duplicate keyword argument '{kw}' in call"),
                                        );
                                    }
                                    kw_names.insert(kw);
                                }
                                if let Some(val) = arg.child_by_field_name("value") {
                                    self.visit_expr(val, scope_id, in_type_checking);
                                }
                            }
                            "list_splat" | "dictionary_splat" => {
                                has_unpack = true;
                                let mut sc = arg.walk();
                                for sub in arg.named_children(&mut sc) {
                                    self.visit_expr(sub, scope_id, in_type_checking);
                                }
                            }
                            _ => {
                                pos_count += 1;
                                self.visit_expr(arg, scope_id, in_type_checking);
                            }
                        }
                    }

                    // W206: Local top-level function arity check.
                    if !has_unpack {
                        if let Some(func) = node.child_by_field_name("function") {
                            if func.kind() == "identifier" {
                                let fname = self.doc.node_text(func);
                                if let Some(arity) = self.top_funcs.get(fname).cloned() {
                                    let is_shadowed = self.is_shadowed_by_local(fname, scope_id);
                                    if !is_shadowed {
                                        self.check_call_arity(
                                            node, fname, &arity, pos_count, &kw_names,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
            "yield" => {
                if !self.in_any_function(scope_id) {
                    push_node_diag(
                        self.out,
                        self.doc,
                        self.ctx,
                        node,
                        DiagnosticSeverity::Error,
                        "E203",
                        "SyntaxError: 'yield' outside function".to_owned(),
                    );
                }
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    self.visit_expr(child, scope_id, in_type_checking);
                }
            }
            "await" => {
                if !self.in_async_function(scope_id) {
                    push_node_diag(
                        self.out,
                        self.doc,
                        self.ctx,
                        node,
                        DiagnosticSeverity::Error,
                        "E203",
                        "SyntaxError: 'await' outside async function".to_owned(),
                    );
                }
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    self.visit_expr(child, scope_id, in_type_checking);
                }
            }
            "named_expression" => {
                if let Some(val) = node.child_by_field_name("value") {
                    self.visit_expr(val, scope_id, in_type_checking);
                }
                if let Some(name_node) = node.child_by_field_name("name") {
                    // Walrus target leaks out of comprehension into enclosing non-comprehension scope.
                    let mut target_scope = scope_id;
                    while self.scopes[target_scope].kind == ScopeKind::Comprehension {
                        if let Some(parent) = self.scopes[target_scope].parent {
                            target_scope = parent;
                        } else {
                            break;
                        }
                    }
                    self.bind_target(name_node, target_scope, BindingKind::Variable, true);
                }
            }
            "lambda" => {
                let lam_scope = self.push_scope(scope_id, ScopeKind::Lambda);
                if let Some(params) = node.child_by_field_name("parameters") {
                    let mut seen_params = HashSet::new();
                    let mut cursor = params.walk();
                    for p in params.named_children(&mut cursor) {
                        if let Some(name_node) = find_param_identifier(p) {
                            let name = self.doc.node_text(name_node).to_owned();
                            self.check_dup_param(&mut seen_params, &name, name_node);
                            self.bind(lam_scope, &name, name_node, BindingKind::Parameter, true);
                        }
                        if let Some(val) = p.child_by_field_name("value") {
                            self.visit_expr(val, scope_id, in_type_checking);
                        }
                    }
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit_expr(body, lam_scope, in_type_checking);
                }
            }
            "list_comprehension"
            | "dictionary_comprehension"
            | "set_comprehension"
            | "generator_expression" => {
                let comp_scope = self.push_scope(scope_id, ScopeKind::Comprehension);
                let mut cursor = node.walk();
                let children: Vec<_> = node.named_children(&mut cursor).collect();
                let mut first_for = true;
                for &child in &children {
                    if child.kind() == "for_in_clause" {
                        if let Some(right) = child.child_by_field_name("right") {
                            let eval_scope = if first_for { scope_id } else { comp_scope };
                            self.visit_expr(right, eval_scope, in_type_checking);
                        }
                        if let Some(left) = child.child_by_field_name("left") {
                            self.bind_target(left, comp_scope, BindingKind::LoopOrTarget, true);
                        }
                        first_for = false;
                    } else if child.kind() == "if_clause" {
                        let mut ic = child.walk();
                        for e in child.named_children(&mut ic) {
                            self.visit_expr(e, comp_scope, in_type_checking);
                        }
                    }
                }
                // Evaluate body element(s) inside `comp_scope` after bindings are registered.
                for &child in &children {
                    if !matches!(child.kind(), "for_in_clause" | "if_clause") {
                        self.visit_expr(child, comp_scope, in_type_checking);
                    }
                }
            }
            "string" => {
                // Only inspect f-string interpolations.
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "interpolation" {
                        if let Some(expr) = child.child_by_field_name("expression") {
                            self.visit_expr(expr, scope_id, in_type_checking);
                        } else {
                            let mut ic = child.walk();
                            for sub in child.named_children(&mut ic) {
                                if !matches!(
                                    sub.kind(),
                                    "format_specifier" | "type_conversion"
                                ) {
                                    self.visit_expr(sub, scope_id, in_type_checking);
                                }
                            }
                        }
                    }
                }
            }
            "dictionary" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "pair" {
                        if let Some(k) = child.child_by_field_name("key") {
                            self.visit_expr(k, scope_id, in_type_checking);
                        }
                        if let Some(v) = child.child_by_field_name("value") {
                            self.visit_expr(v, scope_id, in_type_checking);
                        }
                    } else {
                        self.visit_expr(child, scope_id, in_type_checking);
                    }
                }
            }
            _ => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    self.visit_expr(child, scope_id, in_type_checking);
                }
            }
        }
    }

    fn is_shadowed_by_local(&self, name: &str, scope_id: usize) -> bool {
        let mut cur = Some(scope_id);
        while let Some(sid) = cur {
            if sid == 0 {
                return false;
            }
            if self.scopes[sid].kind != ScopeKind::Class
                && self.scopes[sid].bindings.contains_key(name)
            {
                return true;
            }
            cur = self.scopes[sid].parent;
        }
        false
    }

    fn check_call_arity(
        &mut self,
        call_node: Node<'_>,
        fname: &str,
        arity: &FuncArity,
        pos_count: usize,
        kw_names: &HashSet<String>,
    ) {
        let (line, _) = self.doc.byte_to_line_col(call_node.start_byte());
        if is_suppressed(self.noqa, line, "W206") {
            return;
        }
        for kw in kw_names {
            if !arity.all_params.contains(kw) {
                push_node_diag(
                    self.out,
                    self.doc,
                    self.ctx,
                    call_node,
                    DiagnosticSeverity::Warning,
                    "W206",
                    format!("Unexpected keyword argument '{kw}' for function '{fname}'"),
                );
                return;
            }
        }
        let total_given = pos_count + kw_names.len();
        if pos_count > arity.max_pos {
            push_node_diag(
                self.out,
                self.doc,
                self.ctx,
                call_node,
                DiagnosticSeverity::Warning,
                "W206",
                format!(
                    "'{fname}()' takes at most {} positional argument(s) but {pos_count} given",
                    arity.max_pos
                ),
            );
            return;
        }
        let missing_kw_only = arity
            .kw_only_required
            .iter()
            .any(|req| !kw_names.contains(req));
        if total_given < arity.min_pos || missing_kw_only {
            push_node_diag(
                self.out,
                self.doc,
                self.ctx,
                call_node,
                DiagnosticSeverity::Warning,
                "W206",
                format!(
                    "'{fname}()' missing required argument(s) (expected at least {})",
                    arity.min_pos + arity.kw_only_required.len()
                ),
            );
        }
    }

    fn check_import_stmt_unresolved(&mut self, node: Node<'_>) {
        if !self.ctx.cold_stdlib_ready {
            return;
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            let target = if child.kind() == "aliased_import" {
                child.child_by_field_name("name")
            } else if child.kind() == "dotted_name" {
                Some(child)
            } else {
                None
            };
            let Some(mod_node) = target else {
                continue;
            };
            let full = self.doc.node_text(mod_node).trim();
            let top = full.split('.').next().unwrap_or(full);
            let (line, _) = self.doc.byte_to_line_col(mod_node.start_byte());
            if !is_suppressed(self.noqa, line, "W101") && !self.ctx.module_exists(top) {
                push_node_diag(
                    self.out,
                    self.doc,
                    self.ctx,
                    mod_node,
                    DiagnosticSeverity::Warning,
                    "W101",
                    format!("Unresolved import '{full}'"),
                );
            }
        }
    }

    fn check_import_from_unresolved(&mut self, node: Node<'_>) {
        if !self.ctx.cold_stdlib_ready {
            return;
        }
        let (rel_level, mod_path) = extract_import_from_module(self.doc, node);
        if rel_level > 0 || mod_path.is_empty() {
            return;
        }
        let top = mod_path.split('.').next().unwrap_or(&mod_path);
        let (line, _) = self.doc.byte_to_line_col(node.start_byte());
        if !is_suppressed(self.noqa, line, "W101") && !self.ctx.module_exists(top) {
            let target_node = node.child_by_field_name("module_name").unwrap_or(node);
            push_node_diag(
                self.out,
                self.doc,
                self.ctx,
                target_node,
                DiagnosticSeverity::Warning,
                "W101",
                format!("Unresolved import '{mod_path}'"),
            );
        }
    }

    fn emit_undefined_name(&mut self, node: Node<'_>, name: &str) {
        let (line, _) = self.doc.byte_to_line_col(node.start_byte());
        if is_suppressed(self.noqa, line, "F821") {
            return;
        }
        push_node_diag(
            self.out,
            self.doc,
            self.ctx,
            node,
            DiagnosticSeverity::Error,
            "F821",
            format!("Undefined name '{name}'"),
        );
    }

    fn emit_unused_warnings(&mut self) {
        let is_init = self.ctx.is_init_py();
        for scope in &self.scopes {
            let is_fn_scope = matches!(scope.kind, ScopeKind::Function { .. });
            for (name, binding) in &scope.bindings {
                if binding.used || binding.suppress_unused {
                    continue;
                }
                match binding.kind {
                    BindingKind::Import => {
                        if is_init || self.all_exports.contains(name) {
                            continue;
                        }
                        if is_suppressed(self.noqa, binding.line, "W201") {
                            continue;
                        }
                        push_diag(
                            self.out,
                            self.ctx,
                            binding.line,
                            binding.col,
                            binding.end_line,
                            binding.end_col,
                            binding.start_byte,
                            binding.end_byte,
                            DiagnosticSeverity::Warning,
                            "W201",
                            format!("Unused import '{name}'"),
                        );
                    }
                    BindingKind::Variable if is_fn_scope => {
                        if is_suppressed(self.noqa, binding.line, "W202") {
                            continue;
                        }
                        push_diag(
                            self.out,
                            self.ctx,
                            binding.line,
                            binding.col,
                            binding.end_line,
                            binding.end_col,
                            binding.start_byte,
                            binding.end_byte,
                            DiagnosticSeverity::Warning,
                            "W202",
                            format!("Local variable '{name}' is assigned to but never used"),
                        );
                    }
                    _ => {}
                }
            }
        }
    }
}

fn has_child_kind(node: Node<'_>, kind: &str) -> bool {
    let mut cursor = node.walk();
    let found = node.children(&mut cursor).any(|c| c.kind() == kind);
    found
}

fn find_param_identifier<'t>(param: Node<'t>) -> Option<Node<'t>> {
    if param.kind() == "identifier" {
        return Some(param);
    }
    if let Some(n) = param.child_by_field_name("name") {
        if n.kind() == "identifier" {
            return Some(n);
        }
    }
    let mut cursor = param.walk();
    for child in param.named_children(&mut cursor) {
        if child.kind() == "identifier" {
            return Some(child);
        }
        if matches!(
            child.kind(),
            "list_splat_pattern" | "dictionary_splat_pattern"
        ) {
            if let Some(inner) = find_param_identifier(child) {
                return Some(inner);
            }
        }
    }
    None
}

fn extract_import_from_module(doc: &ParsedDocument, node: Node<'_>) -> (usize, String) {
    let Some(mod_node) = node.child_by_field_name("module_name") else {
        return (0, String::new());
    };
    let text = doc.node_text(mod_node).trim();
    let level = text.bytes().take_while(|&b| b == b'.').count();
    (level, text[level..].to_owned())
}

fn extract_func_arity(doc: &ParsedDocument, fn_node: Node<'_>) -> Option<FuncArity> {
    let params = fn_node.child_by_field_name("parameters")?;
    let mut min_pos = 0usize;
    let mut max_pos = 0usize;
    let mut kw_only = false;
    let mut kw_only_required = HashSet::new();
    let mut all_params = HashSet::new();

    let mut cursor = params.walk();
    for child in params.children(&mut cursor) {
        if child.is_error() || child.is_missing() {
            return None;
        }
        match child.kind() {
            "*" => kw_only = true,
            "/" | "(" | ")" | "," | "comment" => {}
            "list_splat_pattern" | "dictionary_splat_pattern" => return None,
            "identifier" => {
                let name = doc.node_text(child).to_owned();
                all_params.insert(name.clone());
                if kw_only {
                    kw_only_required.insert(name);
                } else {
                    min_pos += 1;
                    max_pos += 1;
                }
            }
            "typed_parameter" => {
                let has_splat = param_has_splat(child);
                if has_splat {
                    return None;
                }
                if let Some(id) = find_param_identifier(child) {
                    let name = doc.node_text(id).to_owned();
                    all_params.insert(name.clone());
                    if kw_only {
                        kw_only_required.insert(name);
                    } else {
                        min_pos += 1;
                        max_pos += 1;
                    }
                } else {
                    return None;
                }
            }
            "default_parameter" | "typed_default_parameter" => {
                if let Some(id) = child.child_by_field_name("name") {
                    let name = doc.node_text(id).to_owned();
                    all_params.insert(name);
                    if !kw_only {
                        max_pos += 1;
                    }
                }
            }
            _ => {}
        }
    }

    Some(FuncArity {
        min_pos,
        max_pos,
        kw_only_required,
        all_params,
    })
}

fn param_has_splat(param: Node<'_>) -> bool {
    let mut cursor = param.walk();
    let found = param.named_children(&mut cursor).any(|c| {
        matches!(
            c.kind(),
            "list_splat_pattern" | "dictionary_splat_pattern"
        )
    });
    found
}

const PYTHON_BUILTINS: &[&str] = &[
    // Constants & dunders
    "True", "False", "None", "Ellipsis", "NotImplemented",
    "__name__", "__file__", "__doc__", "__package__", "__spec__", "__loader__",
    "__cached__", "__builtins__", "__annotations__", "__all__", "__debug__",
    "__path__", "__dict__", "__class__", "__slots__", "__module__", "__qualname__",
    "__version__", "__build_class__", "__import__",
    // Core functions (Python 3.12+)
    "abs", "aiter", "all", "anext", "any", "ascii", "bin", "bool", "breakpoint",
    "bytearray", "bytes", "callable", "chr", "classmethod", "compile", "complex",
    "copyright", "credits", "delattr", "dict", "dir", "divmod", "enumerate", "eval",
    "exec", "exit", "filter", "float", "format", "frozenset", "getattr", "globals",
    "hasattr", "hash", "help", "hex", "id", "input", "int", "isinstance", "issubclass",
    "iter", "len", "license", "list", "locals", "map", "max", "memoryview", "min",
    "next", "object", "oct", "open", "ord", "pow", "print", "property", "quit", "range",
    "repr", "reversed", "round", "set", "setattr", "slice", "sorted", "staticmethod",
    "str", "sum", "super", "tuple", "type", "vars", "zip",
    // Builtin exceptions & warnings
    "BaseException", "BaseExceptionGroup", "Exception", "ExceptionGroup",
    "ArithmeticError", "AssertionError", "AttributeError", "BlockingIOError",
    "BrokenPipeError", "BufferError", "BytesWarning", "ChildProcessError",
    "ConnectionAbortedError", "ConnectionError", "ConnectionRefusedError",
    "ConnectionResetError", "DeprecationWarning", "EOFError", "EncodingWarning",
    "EnvironmentError", "FileExistsError", "FileNotFoundError", "FloatingPointError",
    "FutureWarning", "GeneratorExit", "IOError", "ImportError", "ImportWarning",
    "IndentationError", "IndexError", "InterruptedError", "IsADirectoryError",
    "KeyError", "KeyboardInterrupt", "LookupError", "MemoryError",
    "ModuleNotFoundError", "NameError", "NotADirectoryError", "NotImplementedError",
    "OSError", "OverflowError", "PendingDeprecationWarning", "PermissionError",
    "ProcessLookupError", "RecursionError", "ReferenceError", "ResourceWarning",
    "RuntimeError", "RuntimeWarning", "StopAsyncIteration", "StopIteration",
    "SyntaxError", "SyntaxWarning", "SystemError", "SystemExit", "TabError",
    "TimeoutError", "TypeError", "UnboundLocalError", "UnicodeDecodeError",
    "UnicodeEncodeError", "UnicodeError", "UnicodeTranslateError", "UnicodeWarning",
    "UserWarning", "ValueError", "Warning", "WindowsError", "ZeroDivisionError",
];

const PYTHON_BUILTIN_MODULES: &[&str] = &[
    "builtins", "sys", "time", "math", "itertools", "gc", "atexit", "marshal",
    "errno", "faulthandler", "mmap", "posix", "nt", "winreg", "msvcrt", "zlib",
    "array", "binascii", "cmath", "select", "unicodedata", "io", "os", "re",
    "json", "typing", "pathlib", "datetime", "collections", "functools", "dataclasses",
    "abc", "copy", "enum", "hashlib", "heapq", "inspect", "logging", "operator",
    "random", "shutil", "socket", "sqlite3", "ssl", "string", "struct", "subprocess",
    "tempfile", "threading", "traceback", "unittest", "urllib", "uuid", "warnings",
    "weakref", "_thread", "_io", "_collections", "_functools", "_socket", "_json",
    "_ast", "_signal", "_stat", "_string", "_struct", "_weakref", "_abc", "_codecs",
    "_csv", "_datetime", "_decimal", "_elementtree", "_hashlib", "_heapq", "_lzma",
    "_md5", "_operator", "_pickle", "_queue", "_random", "_sha1", "_sha256", "_sha512",
    "_sqlite3", "_ssl", "_statistics", "_symtable", "_typing", "_uuid", "_warnings",
    "_winapi",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_b_and_diagnostics_handle_persian_utf8_and_escapes_without_panicking() {
        let src = concat!(
            "# کامنت فارسی با ی و ک\r\n",
            "ی\r\n",
            "def f():\r\n",
            "    s = \"متن \\ی 🚀\"  # noqa: F821\n",
            "    \"\"\"توضیحات\n",
            "ی در ابتدای خط\n",
            "    \\ک\"\"\"\r\n",
            "  ک\r\n",
        );
        let doc = ParsedDocument::parse(src.to_owned()).expect("parse");
        let empty_mods = HashSet::new();
        let resolve = |_: &str| false;
        let ctx = DiagnosticsContext {
            doc_id: Some(1),
            path: None,
            workspace_modules: &empty_mods,
            cold_stdlib_ready: false,
            resolve_cold_module: &resolve,
        };
        let diags = collect_diagnostics(&doc, &ctx);
        assert!(
            diags.iter().any(|d| d.code.as_deref() == Some("E104") && d.line == 7),
            "expected E104 for misaligned leading Persian line, got: {diags:?}"
        );
        assert!(
            diags.iter().any(|d| d.code.as_deref() == Some("F821") && d.line == 1),
            "expected F821 for stray `ی` on line 2, got: {diags:?}"
        );
    }
}
