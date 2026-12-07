use std::{
    cell::Cell,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditorState,
    language::{
        IndentContext,
        markdown::{MarkdownCodeParser, MarkdownMount, MarkdownSourceMap},
        rust::{RustDocument, RustNode, indent as rust_indent},
    },
    language_data::NativeSyntax,
};

use super::{
    CLOSED_BY, NodeProp, NodeTypes,
    service_node::{Coordinates, LrSyntaxNode, Syntax},
};

const STRATEGY_LIMIT: usize = 64;

/// A typed LR indentation rule. Return `None` to stop without
/// a column, or call [`LrIndentContext::continue_indent`] to consult ancestors.
pub type LrIndentStrategy = Arc<dyn Fn(&LrIndentContext<'_>) -> Option<usize> + Send + Sync>;

/// The indentation rule associated with a grammar row. An explicit `None`
/// removes a previous rule and allows the default delimiter strategy.
pub static INDENT: LazyLock<NodeProp<Option<LrIndentStrategy>>> = LazyLock::new(NodeProp::new);

#[derive(Clone, Copy)]
enum Resolver<'a> {
    Lr {
        root: LrSyntaxNode<'a>,
        fallback: Option<usize>,
    },
    Rust {
        doc: &'a RustDocument,
        coordinates: Coordinates<'a>,
    },
}

/// The state, line context, and grammar node for an indentation query.
pub struct LrIndentContext<'a> {
    resolver: Resolver<'a>,
    node: LrSyntaxNode<'a>,
    state: Option<&'a EditorState>,
    lines: &'a IndentContext<'a>,
    remaining: &'a Cell<usize>,
}

impl<'a> LrIndentContext<'a> {
    pub fn node(&self) -> LrSyntaxNode<'a> {
        self.node
    }

    /// The current state, or `None` for a syntax-only query.
    pub fn state(&self) -> Option<&'a EditorState> {
        self.state
    }

    /// The query position, settings, and logical lines in host byte coordinates.
    pub fn line_context(&self) -> &IndentContext<'a> {
        self.lines
    }

    /// Indentation at the reference line, with line overrides applied.
    /// If an earlier sibling covers the start of that line, use its line instead.
    pub fn base_indent(&self) -> Option<usize> {
        let root = match self.resolver {
            Resolver::Lr { root, .. } => root,
            Resolver::Rust { doc, coordinates } => {
                return rust_indent::callback_base_indent(
                    doc,
                    self.rust_node(),
                    self.lines,
                    coordinates,
                );
            }
        };
        let text = self.lines.text();
        let start = self.node.range().start;
        let mut reference = text.line_at(start)?.range.start;
        loop {
            let mut at_break = root.resolve_at(reference, false);
            while let Some(parent) = at_break
                .parent()
                .filter(|parent| parent.range().start == at_break.range().start)
            {
                at_break = parent;
            }
            let range = at_break.range();
            if range.end > start || range.start >= reference {
                return self.lines.line_indent(reference, Assoc::After);
            }
            reference = text.line_at(range.start)?.range.start;
        }
    }

    pub(in crate::language) fn base_indent_for(&self, node: LrSyntaxNode<'a>) -> Option<usize> {
        Self { node, ..*self }.base_indent()
    }

    pub(in crate::language) fn indent_closing(&self, closing: char) -> Option<usize> {
        let lines = self.lines;
        let after = lines.text_after_pos(lines.position(), Assoc::After)?;
        self.delimiter_column(
            self.node.children().next()?,
            trim_space(after).starts_with(closing),
        )
    }

    /// Get the next ancestor strategy's result. At most 64 custom strategies
    /// run per query, including repeated requests to continue.
    pub fn continue_indent(&self) -> Option<usize> {
        match self.resolver {
            Resolver::Lr { fallback, .. } => self.indent_from(self.node.parent(), fallback),
            Resolver::Rust { doc, coordinates } => {
                self.rust_from(doc, self.rust_node().parent(), coordinates)
            }
        }
    }

    fn rust_node(&self) -> RustNode<'a> {
        let Syntax::Rust(node) = self.node.syntax else {
            unreachable!("Rust resolver requires a Rust node");
        };
        node
    }

    fn rust_from(
        &self,
        doc: &'a RustDocument,
        start: Option<RustNode<'a>>,
        coordinates: Coordinates<'a>,
    ) -> Option<usize> {
        rust_indent::indentation_from(
            doc,
            start,
            self.lines,
            coordinates,
            Some(&|node, strategy| {
                Self {
                    node: LrSyntaxNode {
                        syntax: Syntax::Rust(node),
                        ..self.node
                    },
                    ..*self
                }
                .run(strategy)
            }),
        )
    }

    fn run(&self, strategy: &LrIndentStrategy) -> Option<usize> {
        self.remaining.set(self.remaining.get().checked_sub(1)?);
        strategy(self)
    }

    fn indent_from(
        &self,
        start: Option<LrSyntaxNode<'a>>,
        fallback: Option<usize>,
    ) -> Option<usize> {
        for node in std::iter::successors(start, |node| node.parent()) {
            let context = Self { node, ..*self };
            if let Some(strategy) = node
                .node_type()
                .and_then(|row| row.prop(&INDENT))
                .and_then(Option::as_ref)
            {
                return context.run(strategy);
            }
            if let Some(open) = node.children().next()
                && let Some(closers) = closers(open)
            {
                return context.delimited(open, closers);
            }
        }
        fallback
    }

    fn delimited(&self, open: LrSyntaxNode<'a>, closers: &[String]) -> Option<usize> {
        let lines = self.lines;
        let pos = lines.position();
        let after = lines.text_after_pos(pos, Assoc::After)?;
        let leading = after.len() - trim_space(after).len();
        let last = self.node.children().next_back()?;
        let closed = !lines.at_double_break()
            && last.range().start == pos + leading
            && closers.iter().any(|name| name == last.name());
        self.delimiter_column(open, closed)
    }

    fn delimiter_column(&self, open: LrSyntaxNode<'a>, closed: bool) -> Option<usize> {
        let lines = self.lines;
        if let Some(end) = self.alignment(open) {
            let at = if closed { open.range().start } else { end };
            return Some(lines.column(at, Assoc::After)?.max(0) as usize);
        }
        Some(
            self.base_indent()?
                .saturating_add(if closed { 0 } else { lines.unit() }),
        )
    }

    fn alignment(&self, open: LrSyntaxNode<'a>) -> Option<usize> {
        let lines = self.lines;
        let open = open.range();
        let line = lines.text().line_at(open.start)?;
        let end = lines
            .simulated_break()
            .filter(|&at| at > line.range.start)
            .map_or(line.range.end, |at| at.min(line.range.end));
        // Pinned Lezer returns distinct wrappers from `childAfter` and `lastChild`,
        // so an eligible last child can supply alignment, even if it is the closer.
        let next = self.node.children().skip(1).find(|node| {
            node.range().end > open.end
                && !node.node_type().map_or_else(
                    || matches!(node.name(), "LineComment" | "BlockComment" | "⚠"),
                    |row| row.is_skipped(),
                )
        })?;
        if next.range().start >= end {
            return None;
        }
        let spaces = lines
            .text()
            .slice(open.end..line.range.end)?
            .bytes()
            .take_while(|&ch| ch == b' ')
            .count();
        Some(open.end + spaces)
    }
}

fn closers(node: LrSyntaxNode<'_>) -> Option<&[String]> {
    if let Some(row) = node.node_type() {
        return row.prop(&CLOSED_BY).map(Vec::as_slice);
    }
    // Local Lezer recovery may erase the term, but retains delimiter names.
    static FALLBACK: LazyLock<[Vec<String>; 3]> =
        LazyLock::new(|| [vec!["}".into()], vec!["]".into()], vec![")".into()]]);
    match node.name() {
        "{" => Some(&FALLBACK[0]),
        "[" => Some(&FALLBACK[1]),
        "(" => Some(&FALLBACK[2]),
        _ => None,
    }
}

pub(in crate::language) fn stock_json_indent() -> [LrIndentStrategy; 2] {
    static STOCK: LazyLock<[LrIndentStrategy; 2]> = LazyLock::new(|| {
        ['}', ']'].map(|closer| {
            let strategy: LrIndentStrategy = Arc::new(move |cx| {
                let after = cx.lines.text_after_pos(cx.lines.position(), Assoc::After)?;
                let extra = if trim_space(after).starts_with(closer) {
                    0
                } else {
                    cx.lines.unit()
                };
                Some(cx.base_indent()?.saturating_add(extra))
            });
            strategy
        })
    });
    STOCK.clone()
}

pub(in crate::language) fn changed_indent_rows(rows: &NodeTypes, stock: &NodeTypes) -> bool {
    !rows.same_set(stock)
        && rows.iter().zip(stock.iter()).any(|(next, old)| {
            match (
                next.prop(&INDENT).and_then(Option::as_ref),
                old.prop(&INDENT).and_then(Option::as_ref),
            ) {
                (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                (None, None) => false,
                _ => true,
            }
        })
}

pub(in crate::language) fn indent_units(units: fn(&str) -> usize) -> LrIndentStrategy {
    Arc::new(move |cx| {
        let lines = cx.line_context();
        let after = lines.text_after_pos(lines.position(), Assoc::After)?;
        Some(
            cx.base_indent()?
                .saturating_add(lines.unit().saturating_mul(units(after))),
        )
    })
}

fn trim_space(text: &str) -> &str {
    text.trim_start_matches(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
}

pub(in crate::language) fn indentation(
    root: LrSyntaxNode<'_>,
    state: Option<&EditorState>,
    lines: &IndentContext<'_>,
    fallback: Option<usize>,
) -> Option<usize> {
    let pos = lines.position();
    let node = root.resolve_at(pos, false);
    // When Markdown enters an XML overlay from its outer stack (not from
    // the left of the caret), it does not descend into unfinished siblings.
    let node = if matches!((root.syntax, root.coordinates), (Syntax::Xml(_), Coordinates::Mount(map)) if map.segment_at(pos, Assoc::Before).is_none())
    {
        node
    } else {
        node.unfinished_before(pos)
    };
    let context = LrIndentContext {
        resolver: Resolver::Lr { root, fallback },
        node,
        state,
        lines,
        remaining: &Cell::new(STRATEGY_LIMIT),
    };
    context.indent_from(Some(node), fallback)
}

pub(in crate::language) fn rust_indentation<'a>(
    doc: &'a RustDocument,
    state: &'a EditorState,
    lines: &'a IndentContext<'a>,
) -> Option<usize> {
    rust_indentation_at(doc, state, lines, Coordinates::Linear(0))
}

fn rust_indentation_at<'a>(
    doc: &'a RustDocument,
    state: &'a EditorState,
    lines: &'a IndentContext<'a>,
    coordinates: Coordinates<'a>,
) -> Option<usize> {
    let local = coordinates.local(lines.position(), Assoc::After)?;
    let start = rust_indent::indentation_node(doc, local)?;
    let node = LrSyntaxNode {
        coordinates,
        ..LrSyntaxNode::rust(start)
    };
    let context = LrIndentContext {
        resolver: Resolver::Rust { doc, coordinates },
        node,
        state: Some(state),
        lines,
        remaining: &Cell::new(STRATEGY_LIMIT),
    };
    context.rust_from(doc, Some(start), coordinates)
}

impl MarkdownMount {
    pub(crate) fn has_rust_indentation(&self) -> bool {
        matches!(self.syntax(), NativeSyntax::Rust(_))
    }

    /// Let Markdown check the typed overlay at segment edges and quote prefixes.
    /// The host's overlay bounds still decide which prefix positions can enter.
    pub(crate) fn accepts_prefix_indent(&self) -> bool {
        matches!(
            self.code_parser(),
            Some(
                MarkdownCodeParser::Cpp(_)
                    | MarkdownCodeParser::Go(_)
                    | MarkdownCodeParser::Java(_)
                    | MarkdownCodeParser::Wast(_)
                    | MarkdownCodeParser::Xml(_)
                    | MarkdownCodeParser::Yaml(_)
            )
        )
    }

    pub(crate) fn keeps_literal_cr(&self) -> bool {
        match self.syntax() {
            NativeSyntax::Css(doc) => doc.uses_lone_cr_breaks() == Some(false),
            NativeSyntax::Json(doc) => !doc.uses_lone_cr_breaks(),
            NativeSyntax::Less(doc) => !doc.uses_lone_cr_breaks(),
            NativeSyntax::LezerGrammar(doc) => !doc.uses_lone_cr_breaks(),
            NativeSyntax::Rust(doc) => !doc.uses_lone_cr_breaks(),
            NativeSyntax::Sass(doc) => !doc.uses_lone_cr_breaks(),
            NativeSyntax::Wast(doc) => !doc.line_policy().lone_cr_breaks(),
            NativeSyntax::Xml(doc) => !doc.uses_lone_cr_breaks(),
            _ => false,
        }
    }

    pub(crate) fn code_indentation(
        &self,
        state: &EditorState,
        lines: &IndentContext<'_>,
    ) -> Option<usize> {
        let map = self.source_map();
        let explicit_lines;
        let lines = if self.keeps_literal_cr() {
            explicit_lines = IndentContext::new(
                state.text(),
                lines.position(),
                lines.settings(),
                lines.options(),
            )?;
            &explicit_lines
        } else {
            lines
        };
        if self.language().is_stylesheet() {
            return stylesheet_indentation(self.syntax(), map, lines);
        }
        if let Some(wast) = self.wast() {
            return wast.indentation_in_markdown(map, state, lines);
        }
        if let NativeSyntax::Rust(doc) = self.syntax()
            && self.has_rust_indentation()
        {
            return rust_indentation_at(doc, state, lines, Coordinates::Mount(map));
        }
        let root = match self.syntax() {
            NativeSyntax::Cpp(doc) if self.accepts_prefix_indent() => doc.service_root()?,
            NativeSyntax::Go(doc) if self.accepts_prefix_indent() => doc.service_root()?,
            NativeSyntax::Java(doc) if self.accepts_prefix_indent() => doc.service_root()?,
            NativeSyntax::Yaml(_) if !self.accepts_prefix_indent() => return None,
            syntax => syntax.lr_root()?,
        };
        indentation(root.in_mount(map), Some(state), lines, None)
    }
}

fn stylesheet_indentation(
    syntax: &NativeSyntax,
    map: MarkdownSourceMap<'_>,
    lines: &IndentContext<'_>,
) -> Option<usize> {
    crate::language::stylesheet_indent::StylesheetIndent::mounted(lines, map).indentation(syntax)
}

impl NativeSyntax {
    pub(in crate::language) fn lr_indentation_in_body(
        &self,
        origin: usize,
        state: &EditorState,
        lines: &IndentContext<'_>,
    ) -> Option<usize> {
        if let Self::Rust(doc) = self {
            return rust_indentation_at(doc, state, lines, Coordinates::Linear(origin));
        }
        let root = LrSyntaxNode {
            coordinates: Coordinates::Linear(origin),
            ..self.lr_editor_root()?
        };
        indentation(root, Some(state), lines, Some(0))
    }
}
