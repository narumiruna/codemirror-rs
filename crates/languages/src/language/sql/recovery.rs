use std::ops::Range;

use super::{Node, SqlNodeKind as Kind, dialect::LexConfig, import_tree, tokenizer};
use crate::language::lezer::{ParseError, Parser};

#[cfg(test)]
mod tests;

const MAX_RETRY_BYTES: usize = 16 * 1024;

/// Accept one deleted semicolon or closing delimiter in a closed group,
/// or one stray delimiter or unrecognized character in a qualified name.
/// An unrecognized character can also follow the last name in a qualified path.
/// The deletion can follow one missing name after a dot before `FROM` or `*`.
/// Also accept one missing name between two leading dots of a single-part path.
pub(super) fn bounded_retry(
    parser: &Parser,
    source: &str,
    original_len: usize,
    strict_error: ParseError,
) -> Option<Vec<Node>> {
    let ParseError::UnexpectedToken { offset, term, .. } = strict_error else {
        return None;
    };
    if original_len > MAX_RETRY_BYTES {
        return None;
    }
    let tail = source.get(offset..)?;
    let ch = tail.chars().next()?;
    let leading_name = term == Some(Kind::Dot as u16) && ch == '.';
    let following = match term {
        Some(term) if term == Kind::Operator as u16 && ch == '*' => Some((Kind::Operator, 1)),
        Some(term)
            if term == Kind::Keyword as u16
                && tail
                    .get(..4)
                    .is_some_and(|s| s.eq_ignore_ascii_case("from")) =>
        {
            Some((Kind::Keyword, 4))
        }
        Some(term) if !leading_name && delimiter(ch).is_none_or(|kind| term != kind as u16) => {
            return None;
        }
        _ => None,
    };
    let tree = parser.parse_recovering(source).ok()?;
    let nodes = import_tree(tree.root());
    let mut errors = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.kind == Kind::Error);
    if let Some((next_kind, width)) = following {
        let (id, _) = errors.next()?;
        missing_name_before(&nodes, id, offset, next_kind, width)?;
    }
    let (error_id, error) = errors.next()?;
    if errors.next().is_some() || (following.is_none() && error.range.start != offset) {
        return None;
    }
    if leading_name {
        return missing_leading_name(&nodes, error_id, offset).then_some(nodes);
    }
    let mut deleted_text = source.get(error.range.clone())?.chars();
    let ch = deleted_text.next()?;
    if deleted_text.next().is_some() {
        return None;
    }
    let deleted = match error.children.as_slice() {
        [] => None,
        [id] if nodes[*id].range == error.range && delimiter(ch) == Some(nodes[*id].kind) => {
            Some(nodes[*id].kind)
        }
        _ => return None,
    };
    if following.is_none() && deleted.map(|kind| kind as u16) != term {
        return None;
    }
    let parent = &nodes[error.parent?];
    let Some(deleted) = deleted else {
        // Keep a trailing deletion under the path. A statement-level error
        // between the path and its alias would break alias lookup.
        return (parent.kind == Kind::CompositeIdentifier
            && matches!(
                qualified_neighbors(&nodes, parent, error_id),
                Some(
                    (Kind::Dot, Some(Kind::Identifier | Kind::QuotedIdentifier))
                        | (
                            Kind::Identifier | Kind::QuotedIdentifier,
                            Some(Kind::Dot) | None
                        )
                )
            ))
        .then_some(nodes);
    };
    if parent.kind == Kind::CompositeIdentifier {
        // Keep the table path intact so the following alias can resolve it.
        return match deleted {
            Kind::OpenParen | Kind::OpenBrace | Kind::OpenBracket => matches!(
                qualified_neighbors(&nodes, parent, error_id),
                Some((Kind::Dot, Some(Kind::Identifier | Kind::QuotedIdentifier)))
            )
            .then_some(nodes),
            Kind::CloseParen | Kind::CloseBrace | Kind::CloseBracket => Some(nodes),
            _ => None,
        };
    }
    if deleted != Kind::Semicolon && closer_index(deleted).is_none() {
        return None;
    }
    let expected = match parent.kind {
        Kind::Parens => Kind::CloseParen,
        Kind::Braces => Kind::CloseBrace,
        Kind::Brackets => Kind::CloseBracket,
        _ => return None,
    };
    let closer = &nodes[*parent.children.last()?];
    (closer.kind == expected && source.get(closer.range.clone()) == Some(expected.name()))
        .then_some(nodes)
}

fn delimiter(ch: char) -> Option<Kind> {
    Some(match ch {
        ';' => Kind::Semicolon,
        '(' => Kind::OpenParen,
        ')' => Kind::CloseParen,
        '{' => Kind::OpenBrace,
        '}' => Kind::CloseBrace,
        '[' => Kind::OpenBracket,
        ']' => Kind::CloseBracket,
        _ => return None,
    })
}

fn missing_name_before(
    nodes: &[Node],
    error_id: usize,
    offset: usize,
    next_kind: Kind,
    width: usize,
) -> Option<()> {
    let error = &nodes[error_id];
    let composite_id = error.parent?;
    let composite = &nodes[composite_id];
    if error.range != (offset..offset)
        || !error.children.is_empty()
        || composite.kind != Kind::CompositeIdentifier
        || composite.children.last() != Some(&error_id)
        || composite.children.iter().rev().skip(1).find_map(|&id| {
            let kind = nodes[id].kind;
            (!kind.is_comment()).then_some(kind)
        }) != Some(Kind::Dot)
    {
        return None;
    }
    let mut siblings = nodes[composite.parent?].children.iter();
    siblings.find(|&&id| id == composite_id)?;
    let next = &nodes[*siblings.next()?];
    // The first unexpected token must survive, and `*` must not be part of a larger operator.
    (next.kind == next_kind && next.range == (offset..offset + width)).then_some(())
}

fn missing_leading_name(nodes: &[Node], error_id: usize, offset: usize) -> bool {
    let error = &nodes[error_id];
    let Some(path) = error.parent.map(|id| &nodes[id]) else {
        return false;
    };
    if error.range != (offset..offset)
        || !error.children.is_empty()
        || path.kind != Kind::CompositeIdentifier
    {
        return false;
    }
    let mut parts = path
        .children
        .iter()
        .copied()
        .filter(|&id| !nodes[id].kind.is_comment());
    parts.next().is_some_and(|id| nodes[id].kind == Kind::Dot)
        && parts.next() == Some(error_id)
        && parts
            .next()
            .is_some_and(|id| nodes[id].kind == Kind::Dot && nodes[id].range.start == offset)
        && parts
            .next()
            .is_some_and(|id| matches!(nodes[id].kind, Kind::Identifier | Kind::QuotedIdentifier))
        && parts.next().is_none()
}

fn qualified_neighbors(
    nodes: &[Node],
    parent: &Node,
    error_id: usize,
) -> Option<(Kind, Option<Kind>)> {
    let mut parts = parent
        .children
        .iter()
        .copied()
        .filter(|&id| !nodes[id].kind.is_comment());
    // `take_while` consumes the error itself; the next item is its right neighbor.
    let previous = parts.by_ref().take_while(|&id| id != error_id).last()?;
    Some((nodes[previous].kind, parts.next().map(|id| nodes[id].kind)))
}

/// Keep usable syntax when the strict runtime cannot finish. Missing tokens
/// are empty errors. Unexpected delimiters keep their token under an error.
pub(super) fn parse(source: &str, config: &LexConfig, comment_breaks_on_cr: bool) -> Vec<Node> {
    let tokens = tokenizer::lex(source, config, comment_breaks_on_cr);
    let end = source.len();
    let mut tree = Recovery {
        tokens: &tokens,
        end,
        at: 0,
        nodes: vec![Node::new(Kind::Script, 0..end, None)],
        groups: Vec::new(),
        open_count: [0; 3],
        statement: None,
        last_end: 0,
    };
    tree.run();
    tree.nodes
}

struct Recovery<'a> {
    tokens: &'a [(Kind, Range<usize>)],
    end: usize,
    at: usize,
    nodes: Vec<Node>,
    groups: Vec<(usize, Kind)>,
    open_count: [usize; 3],
    statement: Option<usize>,
    last_end: usize,
}

impl Recovery<'_> {
    fn run(&mut self) {
        use Kind::*;
        while let Some((kind, range)) = self.tokens.get(self.at).cloned() {
            if kind.is_comment() {
                let next = self.next_element(self.at);
                if next == self.tokens.len() && self.groups.is_empty() {
                    self.finish_statement();
                }
                self.append_until(self.parent(), next);
                continue;
            }
            if let Some((group, closer)) = match kind {
                OpenParen => Some((Parens, CloseParen)),
                OpenBrace => Some((Braces, CloseBrace)),
                OpenBracket => Some((Brackets, CloseBracket)),
                _ => None,
            } {
                self.begin_statement(range.start);
                let id = self.push(self.parent(), group, range.clone());
                self.groups.push((id, closer));
                self.open_count[closer_index(closer).unwrap()] += 1;
                self.append(id);
            } else if let Some(index) = closer_index(kind) {
                if self.open_count[index] == 0 {
                    let error = self.push(self.parent(), Error, range);
                    self.append(error);
                } else {
                    while self
                        .groups
                        .last()
                        .is_some_and(|&(_, closer)| closer != kind)
                    {
                        self.missing_close(range.start);
                    }
                    self.append(self.parent());
                    self.end_group(range.end);
                }
            } else if kind == Semicolon {
                self.begin_statement(range.start);
                while !self.groups.is_empty() {
                    self.missing_close(range.start);
                }
                self.append(self.parent());
                self.finish_statement();
            } else if kind == Error {
                self.append(self.parent());
            } else {
                self.begin_statement(range.start);
                let parent = self.parent();
                if kind == Dot
                    || kind.is_identifier_part()
                        && self
                            .tokens
                            .get(self.next_element(self.at + 1))
                            .is_some_and(|(next, _)| *next == Dot)
                {
                    self.composite(parent, kind == Dot, range.start);
                } else {
                    self.append(parent);
                }
            }
        }
        while !self.groups.is_empty() {
            self.missing_close(self.end);
        }
        self.finish_statement();
    }

    fn next_element(&self, mut at: usize) -> usize {
        while self
            .tokens
            .get(at)
            .is_some_and(|(kind, _)| kind.is_comment())
        {
            at += 1;
        }
        at
    }

    fn composite(&mut self, parent: usize, leading_dot: bool, start: usize) {
        let id = self.push(parent, Kind::CompositeIdentifier, start..start);
        self.append(id);
        if leading_dot && !self.identifier_after_dot(id) {
            self.nodes[id].range.end = self.last_end;
            return;
        }
        let mut had_separator = false;
        loop {
            let next = self.next_element(self.at);
            if !self
                .tokens
                .get(next)
                .is_some_and(|(kind, _)| *kind == Kind::Dot)
            {
                if leading_dot && !had_separator {
                    self.missing_identifier(id, next);
                }
                break;
            }
            had_separator = true;
            self.append_until(id, next + 1);
            self.identifier_after_dot(id);
        }
        self.nodes[id].range.end = self.last_end;
    }

    fn identifier_after_dot(&mut self, id: usize) -> bool {
        let next = self.next_element(self.at);
        if self
            .tokens
            .get(next)
            .is_some_and(|(kind, _)| kind.is_identifier_part())
        {
            self.append_until(id, next + 1);
            true
        } else {
            self.missing_identifier(id, next);
            false
        }
    }

    fn missing_identifier(&mut self, id: usize, next: usize) {
        self.append_until(id, next);
        let pos = self
            .tokens
            .get(next)
            .map_or(self.end, |(_, range)| range.start);
        self.push(id, Kind::Error, pos..pos);
        self.last_end = pos;
    }

    fn parent(&self) -> usize {
        self.groups
            .last()
            .map(|&(id, _)| id)
            .or(self.statement)
            .unwrap_or(0)
    }

    fn begin_statement(&mut self, start: usize) {
        if self.statement.is_none() {
            self.statement = Some(self.push(0, Kind::Statement, start..start));
        }
    }

    fn finish_statement(&mut self) {
        if let Some(id) = self.statement.take() {
            self.nodes[id].range.end = self.last_end;
        }
    }

    fn end_group(&mut self, end: usize) {
        let (group, closer) = self.groups.pop().unwrap();
        self.open_count[closer_index(closer).unwrap()] -= 1;
        self.nodes[group].range.end = end;
    }

    fn missing_close(&mut self, pos: usize) {
        self.push(self.parent(), Kind::Error, pos..pos);
        self.last_end = pos;
        self.end_group(pos);
    }

    fn append_until(&mut self, parent: usize, limit: usize) {
        while self.at < limit {
            self.append(parent);
        }
    }

    fn append(&mut self, parent: usize) {
        let (kind, range) = self.tokens[self.at].clone();
        self.at += 1;
        self.last_end = range.end;
        self.push(parent, kind, range);
    }

    fn push(&mut self, parent: usize, kind: Kind, range: Range<usize>) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node::new(kind, range, Some(parent)));
        self.nodes[parent].children.push(id);
        id
    }
}

fn closer_index(kind: Kind) -> Option<usize> {
    match kind {
        Kind::CloseParen => Some(0),
        Kind::CloseBrace => Some(1),
        Kind::CloseBracket => Some(2),
        _ => None,
    }
}
