use std::{cell::OnceCell, num::NonZeroUsize, sync::LazyLock};

use regex::Regex;

use crate::{
    Assoc, Change, ChangeSet, EditError, EditorSelection, EditorState, Line, RangeEdit, Text,
    Transaction,
    commands::CommandResult,
    count_column,
    language_data::{NativeLanguage, NativeSyntax, attached_language_snapshot},
    utf16,
    view::keymap::KeyBinding,
};

use super::{
    super::indent_service::{IndentStyle, style},
    MarkdownDocument, MarkdownNode as Node,
    MarkdownNodeKind::*,
    markdown_snapshot,
};

/// A Markdown command's edit and its cursor position in the changed document.
#[derive(Debug, Eq, PartialEq)]
pub struct MarkdownEdit {
    pub changes: ChangeSet,
    pub cursor: usize,
}

/// The commands in the stock Markdown markup keymap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkdownMarkupCommand {
    Continue,
    DeleteBackward,
}

impl MarkdownMarkupCommand {
    pub fn run(
        self,
        document: &MarkdownDocument,
        state: &EditorState,
    ) -> Result<Option<Transaction>, EditError> {
        match self {
            Self::Continue => document.continue_markup_transaction(state, true),
            Self::DeleteBackward => document.delete_markup_backward_transaction(state),
        }
    }
}

/// Options for [`insert_newline_continue_markup_command`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MarkdownNewlineConfig {
    /// Let an empty second item make a tight list loose. If false, exit one
    /// level of markup instead. This option does not change how nonempty items
    /// continue in a loose list.
    pub non_tight_lists: bool,
}

impl Default for MarkdownNewlineConfig {
    fn default() -> Self {
        Self {
            non_tight_lists: true,
        }
    }
}

/// Plan the stock Enter command without requiring the stock keymap.
/// Use [`insert_newline_continue_markup_command`] to change the list policy.
pub fn insert_newline_continue_markup(state: &EditorState) -> CommandResult {
    insert_newline_continue_markup_command(MarkdownNewlineConfig::default())(state)
}

/// Build a state command for a custom Enter binding. The command reads the
/// current installed Markdown snapshot, or the active catalog Markdown snapshot
/// if no separate Markdown extension is installed. It can run even when
/// `MarkdownConfig::add_keymap` is false. It does not install bindings or
/// dispatch. Insertions use an adjacent source line ending, or LF if there is
/// none. At an HTML overlay boundary, either side can provide Markdown
/// context, including a quote marker outside the overlay. The command returns
/// no transaction if the state is read-only or any range cannot continue markup.
pub fn insert_newline_continue_markup_command(
    config: MarkdownNewlineConfig,
) -> impl Fn(&EditorState) -> CommandResult {
    move |state| {
        plan_markup(
            state,
            MarkdownMarkupCommand::Continue,
            config.non_tight_lists,
        )
    }
}

/// Plan the stock Backspace command without requiring the stock keymap.
/// It uses the same snapshot and all-or-nothing policy as the Enter command,
/// but requires Markdown context on the left of each caret.
pub fn delete_markup_backward(state: &EditorState) -> CommandResult {
    plan_markup(state, MarkdownMarkupCommand::DeleteBackward, true)
}

fn plan_markup(
    state: &EditorState,
    command: MarkdownMarkupCommand,
    non_tight_lists: bool,
) -> CommandResult {
    if state.read_only() {
        return Ok(None);
    }
    let Some(snapshot) = markdown_snapshot(state).or_else(|| attached_language_snapshot(state))
    else {
        return Ok(None);
    };
    let NativeSyntax::Markdown(document) = snapshot.syntax() else {
        return Ok(None);
    };
    if state.selection().ranges().iter().any(|range| {
        let at = range.range().start;
        let markdown = |side| {
            snapshot.markdown_language_presence_at(at, side) == Some(NativeLanguage::Markdown)
        };
        !range.is_empty()
            || (!markdown(Assoc::Before)
                && (command != MarkdownMarkupCommand::Continue || !markdown(Assoc::After)))
    }) {
        return Ok(None);
    }
    match command {
        MarkdownMarkupCommand::Continue => {
            document.continue_markup_transaction(state, non_tight_lists)
        }
        MarkdownMarkupCommand::DeleteBackward => document.delete_markup_backward_transaction(state),
    }
}

/// Bind Enter and Backspace to the pinned Markdown markup commands.
pub fn markdown_keymap() -> [KeyBinding<MarkdownMarkupCommand>; 2] {
    [
        KeyBinding::new("Enter", MarkdownMarkupCommand::Continue),
        KeyBinding::new("Backspace", MarkdownMarkupCommand::DeleteBackward),
    ]
}

impl MarkdownDocument {
    /// Continue list or quote markup at all cursors in one transaction.
    /// If any range is not a caret, has no markup edit, or belongs to a
    /// different text snapshot, return `None` without a partial plan.
    pub fn continue_markup_transaction(
        &self,
        state: &EditorState,
        non_tight_lists: bool,
    ) -> Result<Option<Transaction>, EditError> {
        let tabs = uses_tab_indent(state);
        self.markup_transaction(
            state,
            |head| {
                self.markup_syntax()
                    .continue_markup(head, non_tight_lists, tabs)
                    .map(MarkupPlan::into_byte)
            },
            "input",
        )
    }

    /// Delete markup at all cursors in one transaction. Use the same
    /// snapshot and all-or-nothing rules as [`Self::continue_markup_transaction`].
    pub fn delete_markup_backward_transaction(
        &self,
        state: &EditorState,
    ) -> Result<Option<Transaction>, EditError> {
        let tabs = uses_tab_indent(state);
        self.markup_transaction(
            state,
            |head| {
                self.markup_syntax()
                    .delete_markup_backward(head, tabs)
                    .map(MarkupPlan::into_byte)
            },
            "delete",
        )
    }

    fn markup_transaction(
        &self,
        state: &EditorState,
        plan: impl Fn(usize) -> Option<MarkdownEdit>,
        event: &str,
    ) -> Result<Option<Transaction>, EditError> {
        if state.text() != &self.text {
            return Ok(None);
        }
        let Some(edits) = state
            .selection()
            .ranges()
            .iter()
            .map(|range| {
                if range.is_empty() {
                    plan(range.head())
                } else {
                    None
                }
            })
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let mut edits = edits.into_iter();
        let transaction = state.change_by_range(|_| {
            let edit = edits.next().expect("one edit for each selection");
            Ok(RangeEdit {
                changes: edit.changes,
                selection: EditorSelection::cursor(edit.cursor, None, None, None),
                effects: Vec::new(),
            })
        })?;
        Ok(Some(
            transaction.with_user_event(event).with_scroll_into_view(),
        ))
    }

    /// Continue the list item or quote at one cursor, or remove an empty level.
    /// On a blank quoted line, padding after the last quote mark is outside
    /// a preceding list. A cursor in that padding can continue or exit the quote.
    /// On a lazy list continuation, indent the new line if the leading
    /// whitespace and marker characters cover the opening marker in UTF-16.
    /// When `non_tight_lists` is true, allow an empty second item to make a list loose.
    pub fn continue_markup(&self, position: usize, non_tight_lists: bool) -> Option<MarkdownEdit> {
        self.markup_syntax()
            .continue_markup(position, non_tight_lists, false)
            .map(MarkupPlan::into_byte)
    }

    /// Delete one level of quote or list markup, when the cursor follows it.
    /// Measure the prefix on continuation lines in UTF-16 code units.
    pub fn delete_markup_backward(&self, position: usize) -> Option<MarkdownEdit> {
        self.markup_syntax()
            .delete_markup_backward(position, false)
            .map(MarkupPlan::into_byte)
    }

    fn markup_syntax(&self) -> MarkupSyntax<'_> {
        MarkupSyntax {
            root: self.root(),
            lines: self.syntax_lines(),
            source: MarkupSource::Bytes(&self.text),
        }
    }
}

/// Borrow the accepted tree and line index. Planning does not parse again.
pub(super) struct MarkupSyntax<'a> {
    pub root: &'a Node,
    pub lines: &'a Text,
    pub source: MarkupSource<'a>,
}

pub(super) enum MarkupSource<'a> {
    Bytes(&'a Text),
    Units(&'a utf16::Text),
}

pub(super) struct MarkupPlan {
    pub changes: ChangeSet,
    pub caret: MarkupCaret,
}

pub(super) enum MarkupCaret {
    Offset {
        // Measure from a position in the old document. The added markup is ASCII.
        at: usize,
        add: usize,
        // Loose lists count the second break at its rendered width.
        wide_break: bool,
    },
    Map(usize),
}

impl MarkupPlan {
    fn into_byte(self) -> MarkdownEdit {
        let cursor = match self.caret {
            MarkupCaret::Offset { at, add, .. } => at + add,
            MarkupCaret::Map(at) => self.changes.map_pos(at, Assoc::Before),
        };
        MarkdownEdit {
            changes: self.changes,
            cursor,
        }
    }
}

impl MarkupSyntax<'_> {
    pub(super) fn continue_markup(
        &self,
        position: usize,
        non_tight_lists: bool,
        tabs: bool,
    ) -> Option<MarkupPlan> {
        let lines = self.lines;
        let line = lines.line_at(position)?;
        let offset = position.checked_sub(line.range.start)?;
        let before_cursor = line.text.get(..offset)?;
        let path = self.root.path(position, true).collect::<Vec<_>>();
        if matches!(self.source, MarkupSource::Bytes(_))
            && in_html_overlay(path.last().copied())
            && in_html_overlay(self.root.path(position, false).last())
        {
            return None;
        }
        let mut context = context(&path, lines);
        // The opening marker is ASCII, but these offsets also apply to lazy
        // continuation lines. Do not use them as byte offsets on those lines.
        let cursor_units = before_cursor.encode_utf16().count();
        while context
            .last()
            .is_some_and(|inner| inner.from > cursor_units)
        {
            context.pop();
        }
        let inner = context.last()?;
        let marker_end = inner.to - inner.after.len();
        if marker_end > cursor_units {
            return None;
        }
        let prefix_end = markup_byte_offset(line.text, inner.to);
        let empty = prefix_end.is_some_and(|end| whitespace(&line.text[end..]));
        let previous = line.number.checked_sub(1).and_then(|n| lines.line(n));
        // For unit plans LF represents a generated break, not source text.
        let br = match self.source {
            MarkupSource::Bytes(text) => lines
                .line(line.number + 1)
                .and_then(|next| text.slice(line.range.end..next.range.start))
                .or_else(|| {
                    previous
                        .as_ref()
                        .and_then(|prev| text.slice(prev.range.end..line.range.start))
                })
                .unwrap_or("\n"),
            MarkupSource::Units(_) => "\n",
        };
        let column = self.line_columns(&line);
        let mut changes = Vec::new();
        if let Some(item) = inner.item.filter(|_| empty) {
            if item.range.start < line.range.start
                && !prefix_end.is_some_and(|end| blank_quote(&line.text[..end]))
            {
                return None;
            }
            let mut items = inner.node.children().filter(|node| node.kind == ListItem);
            let first = items.next()?;
            let second = items.next();
            if first.range.end >= position
                || second.is_some_and(|second| second.range.end < position)
                || previous.as_ref().is_some_and(|prev| blank_quote(prev.text))
                || !non_tight_lists
            {
                let outer = context.iter().rev().nth(1);
                let (start, insert) = outer.map_or_else(
                    || (0, String::new()),
                    |outer| {
                        if outer.item.is_some() {
                            (outer.from, outer.marker())
                        } else {
                            (outer.to, String::new())
                        }
                    },
                );
                let start = line.range.start + markup_byte_offset(line.text, start)?.min(offset);
                let add = insert.len();
                changes.push(Change::new(start..position, insert));
                renumber(inner, lines, -1, &mut changes);
                if let Some(outer) = outer {
                    renumber(outer, lines, 1, &mut changes);
                }
                return edit(changes, start, add, false);
            }
            let insert = blank_line(&context, &column, tabs) + br;
            let add = insert.len();
            return edit(
                vec![Change::new(line.range.start..line.range.start, insert)],
                position,
                add,
                false,
            );
        }
        if inner.item.is_none()
            && empty
            && let Some(prev) = previous
            && let Some(at) = prev
                .text
                .trim_end_matches(js_space)
                .strip_suffix('>')
                .map(str::len)
            && markup_byte_offset(prev.text, inner.from) == Some(at)
        {
            changes.push(Change::new(prev.range.start + at..prev.range.end, ""));
            let start = line.range.start + markup_byte_offset(line.text, inner.from)?;
            changes.push(Change::new(start..line.range.end, ""));
            return Some(MarkupPlan {
                changes: ChangeSet::new(changes).ok()?,
                caret: MarkupCaret::Map(position),
            });
        }
        renumber(inner, lines, 1, &mut changes);
        let continued = inner
            .item
            .is_some_and(|item| item.range.start < line.range.start);
        let mut insert = String::new();
        if !continued
            || line
                .text
                .chars()
                .take_while(|&ch| {
                    js_space(ch)
                        || ch.is_ascii_digit()
                        || matches!(ch, '.' | ')' | '-' | '+' | '*' | '>')
                })
                .count()
                >= inner.to
        {
            for (i, ctx) in context.iter().enumerate() {
                if let Some(next) = context.get(i + 1) {
                    insert.push_str(
                        &ctx.blank(Some(column(next.from).saturating_sub(insert.len())), true),
                    );
                } else if continued {
                    insert.push_str(&ctx.blank(None, true));
                } else {
                    insert.push_str(&ctx.marker());
                }
            }
        }
        normalize_indent(&mut insert, tabs);
        let is_loose = loose(inner.node, lines);
        if is_loose {
            insert = blank_line(&context, &column, tabs) + br + &insert;
        }
        let start = line.range.start + before_cursor.trim_end_matches(js_space).len();
        let insert = br.to_owned() + &insert;
        let add = insert.len();
        changes.push(Change::new(start..position, insert));
        edit(changes, start, add, is_loose)
    }

    pub(super) fn delete_markup_backward(&self, position: usize, tabs: bool) -> Option<MarkupPlan> {
        let lines = self.lines;
        let line = lines.line_at(position)?;
        let offset = position.checked_sub(line.range.start)?;
        let before_cursor = line.text.get(..offset)?;
        let mut path = self.root.path(position, true).collect::<Vec<_>>();
        if matches!(self.source, MarkupSource::Bytes(_)) && in_html_overlay(path.last().copied()) {
            return None;
        }
        let mut scan = position;
        if path.last().is_some_and(|(node, _)| is_mark(node)) {
            scan = path.pop()?.0.range.start;
        }
        while let Some((node, _)) = path.last().copied() {
            let Some(prev) = node.children().rev().find(|child| child.range.start < scan) else {
                break;
            };
            if is_mark(prev) {
                scan = prev.range.start;
            } else if matches!(prev.kind, OrderedList | BulletList) {
                let last = prev.children.last()?;
                path.push((prev, &[]));
                path.push((last, &[]));
                scan = last.range.end;
            } else {
                break;
            }
        }
        let context = context(&path, lines);
        let inner = context.last()?;
        let space_end = inner.to - inner.after.len() + usize::from(!inner.after.is_empty());
        let cursor_units = before_cursor.encode_utf16().count();
        if cursor_units > space_end {
            let padding_start = markup_byte_offset(before_cursor, space_end)?;
            if !whitespace(&before_cursor[padding_start..]) {
                return None;
            }
            let start = line.range.start + padding_start;
            return edit(vec![Change::new(start..position, "")], start, 0, false);
        }
        if cursor_units != space_end {
            return None;
        }
        let prefix_end = markup_byte_offset(line.text, inner.to)?;
        if !(inner
            .item
            .is_some_and(|item| line.range.start <= item.range.start)
            || blank_quote(&line.text[..prefix_end]))
        {
            return None;
        }
        let marker_start = markup_byte_offset(before_cursor, inner.from)?;
        let start = line.range.start + marker_start;
        if inner
            .item
            .is_some_and(|item| inner.node.range.start < item.range.start)
            && !whitespace(&line.text[marker_start..prefix_end])
        {
            let column = self.line_columns(&line);
            let mut insert = inner.blank(Some(column(inner.to) - column(inner.from)), true);
            if start == line.range.start {
                normalize_indent(&mut insert, tabs);
            }
            let add = insert.len();
            return edit(
                vec![Change::new(start..line.range.start + prefix_end, insert)],
                start,
                add,
                false,
            );
        }
        (start < position)
            .then(|| edit(vec![Change::new(start..position, "")], start, 0, false))
            .flatten()
    }

    fn line_columns<'a>(&'a self, line: &'a Line<'_>) -> impl Fn(usize) -> usize + 'a {
        let units = OnceCell::new();
        move |end| match self.source {
            MarkupSource::Bytes(_) => columns(line.text, end),
            MarkupSource::Units(text) => utf16::count_column(
                units.get_or_init(|| text.line(line.number).unwrap().text.to_units()),
                NonZeroUsize::new(4).unwrap(),
                end,
            ),
        }
    }
}

fn in_html_overlay(deepest: Option<(&Node, &[Node])>) -> bool {
    // An HTML overlay excludes the host node's children (quote marks).
    // If this side resolves to a child, it remains Markdown.
    deepest.is_some_and(|(node, _)| matches!(node.kind, HTMLBlock | HTMLTag | CommentBlock))
}

fn is_mark(node: &Node) -> bool {
    matches!(node.kind, QuoteMark | ListMark)
}

struct Context<'a> {
    node: &'a Node,
    item: Option<&'a Node>,
    from: usize,
    to: usize,
    before: &'a str,
    after: &'a str,
    marker: String,
    number: Option<u32>,
}

impl Context<'_> {
    fn blank(&self, width: Option<usize>, trailing: bool) -> String {
        let mut s = self.before.to_owned();
        if self.item.is_none() {
            s.push('>');
        }
        let n = width
            .unwrap_or(self.to - self.from - self.after.len())
            .saturating_sub(s.len());
        s.extend(std::iter::repeat_n(' ', n));
        if width.is_none() && trailing {
            s.push_str(self.after);
        }
        s
    }

    fn marker(&self) -> String {
        let mut s = self.before.to_owned();
        if let Some(n) = self.number {
            s.push_str(&(n + 1).to_string());
        }
        s + &self.marker + self.after
    }
}

fn context<'a>(path: &[(&'a Node, &'a [Node])], text: &'a Text) -> Vec<Context<'a>> {
    static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^>( ?)").unwrap());
    static ORDERED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^( *)([0-9]+)([.)])( *)").unwrap());
    static BULLET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^( *)([-+*])( {1,4}\[[ xX]\])?( +)").unwrap());
    let mut result = Vec::new();
    for (i, &(node, _)) in path.iter().enumerate() {
        if node.kind == FencedCode {
            return Vec::new();
        }
        if !matches!(node.kind, Blockquote | ListItem) {
            continue;
        }
        let Some(line) = text.line_at(node.range.start) else {
            continue;
        };
        let byte = node.range.start - line.range.start;
        let (prefix, rest) = line.text.split_at(byte);
        let from = prefix.encode_utf16().count();
        if node.kind == Blockquote {
            if let Some(m) = QUOTE.captures(rest) {
                result.push(Context {
                    node,
                    item: None,
                    from,
                    to: from + m[0].len(),
                    before: "",
                    after: m.get(1).unwrap().as_str(),
                    marker: ">".into(),
                    number: None,
                });
            }
        } else if let Some(&(list, _)) = path.get(i.wrapping_sub(1)) {
            let ordered = list.kind == OrderedList;
            if let Some(m) = if ordered {
                ORDERED.captures(rest)
            } else {
                BULLET.captures(rest)
            } {
                let mut after = m.get(4).unwrap().as_str();
                let mut to = from + m[0].len();
                if (ordered && after.len() >= 4) || (!ordered && after.len() > 4) {
                    after = &after[..after.len() - 4];
                    to -= 4;
                }
                let (marker, number) = if ordered {
                    (m[3].into(), m[2].parse().ok())
                } else {
                    let task = m
                        .get(3)
                        .map_or_else(String::new, |task| task.as_str().replace(['x', 'X'], " "));
                    (m[2].to_owned() + &task, None)
                };
                result.push(Context {
                    node: list,
                    item: Some(node),
                    from,
                    to,
                    before: m.get(1).unwrap().as_str(),
                    after,
                    marker,
                    number,
                });
            }
        }
    }
    result
}

fn renumber(context: &Context<'_>, text: &Text, delta: i32, changes: &mut Vec<Change>) {
    let (Some(item), Some(mut previous)) = (context.item, context.number) else {
        return;
    };
    for item in context
        .node
        .children()
        .filter(|n| n.kind == ListItem && n.range.start > item.range.start)
    {
        let Some(mark) = item.children().find(|node| node.kind == ListMark) else {
            break;
        };
        let Some(number) = text
            .slice(mark.range.start..mark.range.end - 1)
            .and_then(|s| s.parse::<u32>().ok())
        else {
            break;
        };
        if number != previous + 1 {
            break;
        }
        changes.push(Change::new(
            mark.range.start..mark.range.end - 1,
            (i64::from(number) + i64::from(delta)).to_string(),
        ));
        previous = number;
    }
}

fn loose(node: &Node, text: &Text) -> bool {
    let mut items = node.children().filter(|n| n.kind == ListItem);
    let Some((first, second)) = items.next().zip(items.next()) else {
        return false;
    };
    let Some((line1, line2)) = text
        .line_at(first.range.end)
        .zip(text.line_at(second.range.start))
    else {
        return false;
    };
    line1.number + usize::from(!blank_quote(line1.text)) < line2.number
}

fn blank_line(context: &[Context<'_>], column: impl Fn(usize) -> usize, tabs: bool) -> String {
    let mut s = String::new();
    let count = context.len().saturating_sub(1);
    for (i, ctx) in context.iter().take(count).enumerate() {
        let width = (i + 1 < count).then(|| column(context[i + 1].from).saturating_sub(s.len()));
        s.push_str(&ctx.blank(width, width.is_some()));
    }
    normalize_indent(&mut s, tabs);
    s
}

fn uses_tab_indent(state: &EditorState) -> bool {
    style(state) == IndentStyle::parse("\t").expect("single tab indent style")
}

fn normalize_indent(content: &mut String, tabs: bool) {
    if tabs {
        let first = content
            .bytes()
            .take_while(|&b| matches!(b, b' ' | b'\t'))
            .count();
        let width = columns(content, first);
        if width != 0 {
            let indent = "\t".repeat(width / 4) + &" ".repeat(width % 4);
            content.replace_range(..first, &indent);
        }
    }
}

// Like a JavaScript slice, clamp past the end. A split surrogate is not
// whitespace on either side, and cannot be the endpoint of a native edit.
fn markup_byte_offset(text: &str, mut offset: usize) -> Option<usize> {
    for (byte, ch) in text.char_indices() {
        if offset == 0 {
            return Some(byte);
        }
        offset = offset.checked_sub(ch.len_utf16())?;
    }
    Some(text.len())
}

fn columns(line: &str, end: usize) -> usize {
    // Counting columns includes a cluster that starts before the limit,
    // even if that limit splits its first code point.
    let byte = markup_byte_offset(line, end)
        .or_else(|| markup_byte_offset(line, end + 1))
        .expect("UTF-16 position or end of line");
    count_column(line, NonZeroUsize::new(4).unwrap(), byte).expect("character boundary")
}

fn whitespace(text: &str) -> bool {
    text.chars().all(js_space)
}
fn blank_quote(text: &str) -> bool {
    text.chars().all(|ch| ch == '>' || js_space(ch))
}
fn js_space(ch: char) -> bool {
    (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}'
}

fn edit(changes: Vec<Change>, at: usize, add: usize, wide_break: bool) -> Option<MarkupPlan> {
    Some(MarkupPlan {
        changes: ChangeSet::new(changes).ok()?,
        caret: MarkupCaret::Offset {
            at,
            add,
            wide_break,
        },
    })
}
