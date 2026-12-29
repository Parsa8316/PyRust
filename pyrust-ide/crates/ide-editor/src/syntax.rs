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
    Number,
    Function,
    Type,
    Constant,
    Variable,
    Builtin,
    Operator,
    Property,
    Decorator,
}

impl HighlightKind {
    fn priority(self) -> u8 {
        match self {
            Self::Plain => 0,
            Self::Variable => 1,
            Self::Operator => 2,
            Self::Property => 3,
            Self::Function => 4,
            Self::Type => 5,
            Self::Constant => 6,
            Self::Builtin => 7,
            Self::Decorator => 8,
            Self::Number => 9,
            Self::Keyword => 10,
            Self::String => 11,
            Self::Comment => 12,
        }
    }

    fn from_capture_name(name: &str) -> Self {
        if name.starts_with("comment") {
            Self::Comment
        } else if name.starts_with("string") || name.starts_with("escape") {
            Self::String
        } else if name.starts_with("keyword") {
            Self::Keyword
        } else if name.starts_with("number") || name.starts_with("float") {
            Self::Number
        } else if name.starts_with("decorator") {
            Self::Decorator
        } else if name.ends_with(".builtin") {
            Self::Builtin
        } else if name.starts_with("function") {
            Self::Function
        } else if name.starts_with("type") || name.starts_with("constructor") {
            Self::Type
        } else if name.starts_with("constant") {
            Self::Constant
        } else if name.starts_with("property") || name.starts_with("attribute") {
            Self::Property
        } else if name.starts_with("operator") {
            Self::Operator
        } else if name.starts_with("variable") {
            Self::Variable
        } else {
            Self::Plain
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
    capture_kinds: Vec<HighlightKind>,
}

impl PythonHighlighter {
    pub fn new(rope: &Rope) -> Self {
        let language: Language = tree_sitter_python::LANGUAGE.into();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("failed to load tree-sitter-python language");

        let query = Query::new(&language, tree_sitter_python::HIGHLIGHTS_QUERY)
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
            if kind == HighlightKind::Plain {
                continue;
            }

            let node_range = capture.node.byte_range();
            let start = node_range.start.max(byte_range.start) - byte_range.start;
            let end = node_range.end.min(byte_range.end) - byte_range.start;
            if start >= end {
                continue;
            }

            for slot in &mut styles[start..end] {
                if kind.priority() >= slot.priority() {
                    *slot = kind;
                }
            }
        }

        styles
    }
}
