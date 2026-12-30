use ropey::Rope;
use std::ops::Range;
use streaming_iterator::StreamingIterator;
use tree_sitter::{InputEdit, Language, Node, Parser, Query, QueryCursor, TextProvider, Tree};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightKind {
    Plain,
    Comment,
    Keyword,
    String,
    Escape,
    Number,
    Function,
    Type,
    Constant,
    Variable,
    Parameter,
    Builtin,
    Operator,
    Property,
    Decorator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureKind {
    Style(HighlightKind),
    Interpolation,
}

const EXTRA_HIGHLIGHTS_QUERY: &str = r#"
(decorator "@" @decorator)
(decorator (identifier) @decorator)
(decorator (attribute attribute: (identifier) @decorator))
(decorator (call function: (identifier) @decorator))
(decorator (call function: (attribute attribute: (identifier) @decorator)))

(class_definition name: (identifier) @type)

(parameters (identifier) @variable.parameter)
(parameters (list_splat_pattern (identifier) @variable.parameter))
(parameters (dictionary_splat_pattern (identifier) @variable.parameter))
(default_parameter name: (identifier) @variable.parameter)
(typed_parameter (identifier) @variable.parameter)
(typed_parameter (list_splat_pattern (identifier) @variable.parameter))
(typed_parameter (dictionary_splat_pattern (identifier) @variable.parameter))
(typed_default_parameter name: (identifier) @variable.parameter)

[
  "and"
  "in"
  "is"
  "not"
  "or"
  "is not"
  "not in"
] @keyword
"#;

impl HighlightKind {
    fn priority(self) -> u8 {
        match self {
            Self::Plain => 0,
            Self::Variable => 1,
            Self::Operator => 2,
            Self::Parameter => 3,
            Self::Property => 4,
            Self::Function => 5,
            Self::Type => 6,
            Self::Constant => 7,
            Self::Builtin => 8,
            Self::Decorator => 9,
            Self::Number => 10,
            Self::Keyword => 11,
            Self::String => 12,
            Self::Escape => 13,
            Self::Comment => 14,
        }
    }

    fn from_capture_name(name: &str) -> CaptureKind {
        if name == "embedded" {
            CaptureKind::Interpolation
        } else if name.starts_with("comment") {
            CaptureKind::Style(Self::Comment)
        } else if name.starts_with("escape") || name == "punctuation.special" {
            CaptureKind::Style(Self::Escape)
        } else if name.starts_with("string") {
            CaptureKind::Style(Self::String)
        } else if name.starts_with("keyword") || name == "constant.builtin" {
            CaptureKind::Style(Self::Keyword)
        } else if name.starts_with("number") || name.starts_with("float") {
            CaptureKind::Style(Self::Number)
        } else if name.starts_with("decorator") {
            CaptureKind::Style(Self::Decorator)
        } else if name.ends_with(".builtin") {
            CaptureKind::Style(Self::Builtin)
        } else if name.starts_with("function") {
            CaptureKind::Style(Self::Function)
        } else if name.starts_with("type") || name.starts_with("constructor") {
            CaptureKind::Style(Self::Type)
        } else if name.starts_with("constant") {
            CaptureKind::Style(Self::Constant)
        } else if name.starts_with("property") || name.starts_with("attribute") {
            CaptureKind::Style(Self::Property)
        } else if name.starts_with("operator") {
            CaptureKind::Style(Self::Operator)
        } else if name == "variable.parameter" {
            CaptureKind::Style(Self::Parameter)
        } else if name.starts_with("variable") {
            CaptureKind::Style(Self::Variable)
        } else {
            CaptureKind::Style(Self::Plain)
        }
    }
}

/// خواندن مستقیم متن از Rope بدون ساختن کپی String
struct RopeTextProvider<'a>(&'a Rope);

impl<'a> TextProvider<&'a [u8]> for RopeTextProvider<'a> {
    type I = std::iter::Map<ropey::iter::Chunks<'a>, fn(&'a str) -> &'a [u8]>;

    fn text(&mut self, node: Node) -> Self::I {
        self.0
            .byte_slice(node.byte_range())
            .chunks()
            .map(str::as_bytes as fn(&'a str) -> &'a [u8])
    }
}

pub struct PythonHighlighter {
    parser: Parser,
    tree: Option<Tree>,
    query: Query,
    cursor: QueryCursor,
    capture_kinds: Vec<CaptureKind>,
}

impl PythonHighlighter {
    pub fn new(rope: &Rope) -> Self {
        let language: Language = tree_sitter_python::LANGUAGE.into();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("failed to load tree-sitter-python language");

        let combined_query = format!(
            "{}\n{}",
            tree_sitter_python::HIGHLIGHTS_QUERY,
            EXTRA_HIGHLIGHTS_QUERY
        );
        let query = Query::new(&language, &combined_query)
            .expect("failed to compile Python highlight query");

        let capture_kinds = query
            .capture_names()
            .iter()
            .map(|name| HighlightKind::from_capture_name(name))
            .collect();

        let mut this = Self {
            parser,
            tree: None,
            query,
            cursor: QueryCursor::new(),
            capture_kinds,
        };
        this.reparse(rope);
        this
    }

    pub fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    pub fn apply_edit(&mut self, rope: &Rope, edit: InputEdit) {
        if let Some(tree) = &mut self.tree {
            tree.edit(&edit);
        }
        self.reparse(rope);
    }

    fn reparse(&mut self, rope: &Rope) {
        self.tree = self.parser.parse_with(
            &mut |byte_idx, _position| {
                if byte_idx >= rope.len_bytes() {
                    return &b""[..];
                }
                let (chunk, chunk_byte_idx, _, _) = rope.chunk_at_byte(byte_idx);
                &chunk.as_bytes()[byte_idx - chunk_byte_idx..]
            },
            self.tree.as_ref(),
        );
    }

    /// فقط محدوده بایتی خطوط قابل مشاهده را رنگ‌آمیزی می‌کند
    pub fn highlight_range(&mut self, rope: &Rope, byte_range: Range<usize>) -> Vec<HighlightKind> {
        let len = byte_range.end.saturating_sub(byte_range.start);
        // محافظت در برابر فایل‌های تک‌خطیِ بسیار غول‌پیکر (Minified)
        if len == 0 || len > 256 * 1024 {
            return Vec::new();
        }

        let mut styles = vec![HighlightKind::Plain; len];
        let Some(tree) = &self.tree else {
            return styles;
        };

        self.cursor.set_byte_range(byte_range.clone());
        let mut captures =
            self.cursor
                .captures(&self.query, tree.root_node(), RopeTextProvider(rope));

        while let Some((m, capture_idx)) = captures.next() {
            let capture = m.captures[*capture_idx];
            let kind = self.capture_kinds[capture.index as usize];
            if kind == CaptureKind::Style(HighlightKind::Plain) {
                continue;
            }

            let node_range = capture.node.byte_range();
            let start = node_range.start.max(byte_range.start) - byte_range.start;
            let end = node_range.end.min(byte_range.end) - byte_range.start;
            if start >= end {
                continue;
            }

            match kind {
                CaptureKind::Interpolation => {
                    for slot in &mut styles[start..end] {
                        if *slot == HighlightKind::String {
                            *slot = HighlightKind::Plain;
                        }
                    }
                }
                CaptureKind::Style(style) => {
                    for slot in &mut styles[start..end] {
                        if style.priority() >= slot.priority() {
                            *slot = style;
                        }
                    }
                }
            }
        }

        styles
    }
}

#[cfg(test)]
mod tests {
    use super::{HighlightKind, PythonHighlighter};
    use ropey::Rope;

    #[test]
    fn highlights_fstring_interpolation_params_decorators_and_keyword_ops() {
        let src = "@property\ndef greet(name: str, count: int = 1) -> str:\n    if name and count is not None:\n        return f\"Hi {name}!\\n{d['k']}\"\nclass my_cls:\n    pass\n";
        let rope = Rope::from_str(src);
        let mut hl = PythonHighlighter::new(&rope);
        let styles = hl.highlight_range(&rope, 0..src.len());

        let at = |needle: &str| {
            let idx = src.find(needle).expect("needle not found");
            styles[idx]
        };

        assert_eq!(at("@property"), HighlightKind::Decorator);
        assert_eq!(at("property"), HighlightKind::Decorator);
        assert_eq!(at("greet"), HighlightKind::Function);
        assert_eq!(at("name: str"), HighlightKind::Parameter);
        assert_eq!(at("count: int"), HighlightKind::Parameter);
        assert_eq!(at("and "), HighlightKind::Keyword);
        assert_eq!(at("is not"), HighlightKind::Keyword);
        assert_eq!(at("None"), HighlightKind::Keyword);
        assert_eq!(at("{name}"), HighlightKind::Escape);
        assert_eq!(at("name}!"), HighlightKind::Variable);
        assert_eq!(at("}!"), HighlightKind::Escape);
        assert_eq!(at("\\n"), HighlightKind::Escape);
        assert_eq!(at("'k'"), HighlightKind::String);
        assert_eq!(at("Hi "), HighlightKind::String);
        assert_eq!(at("my_cls"), HighlightKind::Type);
    }
}
