//! Local recovery with the pinned HTML tag context rules. This parser keeps
//! an explicit stack so incomplete or deeply nested input does not recurse.

use std::{collections::HashMap, ops::Range};

use super::{
    HtmlNodeKind::{self, *},
    HtmlOptions, Node, lexer,
};

pub(super) fn parse(source: &str, options: HtmlOptions) -> Vec<Node> {
    let mut parser = Parser {
        source,
        options,
        pos: 0,
        nodes: Vec::new(),
        elements: Vec::new(),
        active: HashMap::new(),
        foreign: 0,
        references: lexer::References::default(),
    };
    parser.add(None, Document, 0..source.len());
    if source.is_empty() {
        parser.leaf(0, Error, 0..0);
    }
    while parser.pos < source.len() {
        parser.entity();
    }
    while !parser.elements.is_empty() {
        let element = parser.elements.last().unwrap();
        parser.finish(parser.pos, element.report_unclosed);
    }
    parser.nodes
}

struct ElementContext {
    id: usize,
    name: String,
    report_unclosed: bool,
}

struct Parser<'a> {
    source: &'a str,
    options: HtmlOptions,
    pos: usize,
    nodes: Vec<Node>,
    elements: Vec<ElementContext>,
    active: HashMap<String, usize>,
    foreign: usize,
    references: lexer::References,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn parent(&self) -> usize {
        self.elements.last().map_or(0, |frame| frame.id)
    }

    fn add(&mut self, parent: Option<usize>, kind: HtmlNodeKind, range: Range<usize>) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node {
            kind,
            range,
            parent,
            children: Vec::new(),
        });
        if let Some(parent) = parent {
            self.nodes[parent].children.push(id);
        }
        id
    }

    fn start(&mut self, parent: usize, kind: HtmlNodeKind) -> usize {
        self.add(Some(parent), kind, self.pos..self.pos)
    }

    fn leaf(&mut self, parent: usize, kind: HtmlNodeKind, range: Range<usize>) {
        self.add(Some(parent), kind, range);
    }

    fn consume(&mut self, parent: usize, kind: HtmlNodeKind, len: usize) {
        self.leaf(parent, kind, self.pos..self.pos + len);
        self.pos += len;
    }

    fn finish(&mut self, end: usize, error: bool) {
        let ElementContext { id, name, .. } = self.elements.pop().unwrap();
        if error {
            self.leaf(id, Error, end..end);
        }
        self.nodes[id].range.end = end;
        let count = self.active.get_mut(&name).unwrap();
        *count -= 1;
        if *count == 0 {
            self.active.remove(&name);
        }
        self.foreign -= usize::from(lexer::is_foreign(&name));
    }

    fn entity(&mut self) {
        let parent = self.parent();
        let rest = self.rest();
        if rest.starts_with('&') {
            self.reference(parent);
        } else if let Some(comment) = rest.strip_prefix("<!--") {
            let close = comment.find("-->");
            let end = close.map_or(rest.len(), |from| from + 7);
            self.consume(parent, Comment, end);
            if close.is_none() {
                let id = self.nodes.len() - 1;
                self.leaf(id, Error, self.pos..self.pos);
            }
        } else if let Some(instruction) = rest.strip_prefix("<?") {
            if let Some(close) = instruction.find("?>") {
                self.consume(parent, ProcessingInst, close + 4);
            } else {
                self.consume(parent, Error, 2);
            }
        } else if rest.starts_with("<!doctype") || rest.starts_with("<!DOCTYPE") {
            if let Some(close) = rest.find('>') {
                while !self.elements.is_empty() {
                    self.finish(self.pos, true);
                }
                self.consume(0, DoctypeDecl, close + 1);
            } else {
                self.consume(parent, Error, 2);
            }
        } else if rest.starts_with("<!") {
            self.consume(parent, Error, 2);
        } else if let Some(after) = rest.strip_prefix("</") {
            let name = lexer::context_name(after);
            if name.is_empty() {
                self.consume(parent, IncompleteCloseTag, 2);
            } else {
                self.close_tag(&name);
            }
        } else if let Some(after) = rest.strip_prefix('<') {
            let name = lexer::context_name(after);
            if name.is_empty() {
                self.consume(parent, IncompleteTag, 1);
            } else {
                self.open_tag(name);
            }
        } else {
            self.consume(
                parent,
                Text,
                lexer::prefix(rest, |ch| !matches!(ch, '<' | '&')),
            );
        }
    }

    fn reference(&mut self, parent: usize) {
        let (kind, end) = self.references.read(self.source, self.pos);
        self.consume(parent, kind, end - self.pos);
    }

    fn open_tag(&mut self, name: String) {
        while self
            .elements
            .last()
            .is_some_and(|parent| lexer::close_on_open(&parent.name, &name))
        {
            self.finish(self.pos, false);
        }
        let element = self.start(self.parent(), Element);
        let tag = self.start(element, OpenTag);
        self.consume(tag, StartTag, 1);
        self.tag_name(tag, lexer::name_len(self.rest()));
        let raw = lexer::raw_kind(&name);
        let void = lexer::is_void(&name);
        let allow_self_close =
            self.options.self_closing_tags || self.foreign != 0 || lexer::is_foreign(&name);
        let mut has_missing_value = false;
        let (self_closed, report_unclosed) = loop {
            self.pos += lexer::space_len(self.rest());
            if self.rest().starts_with("/>") {
                self.consume(
                    tag,
                    if allow_self_close {
                        SelfClosingEndTag
                    } else {
                        EndTag
                    },
                    2,
                );
                break (allow_self_close || void, false);
            }
            if self.rest().starts_with('>') {
                self.consume(tag, EndTag, 1);
                break (void, false);
            }
            let len = lexer::attribute_name_len(self.rest());
            if len != 0 {
                if self.attribute(tag, len) {
                    self.leaf(tag, Error, self.pos..self.pos);
                    break (void, false);
                }
                let attr = *self.nodes[tag].children.last().unwrap();
                let last = *self.nodes[attr].children.last().unwrap();
                has_missing_value |= self.nodes[last].kind == Error;
            } else if raw.is_some() {
                // Recover the missing `>` at the next token (or EOF), after
                // tag whitespace. The raw tokenizer starts at that position.
                self.leaf(tag, Error, self.pos..self.pos);
                break (false, false);
            } else if let Some(ch) = self.rest().chars().next().filter(|&ch| ch != '<') {
                if has_missing_value {
                    // Keep the existing recovery for a malformed attribute value.
                    self.consume(tag, Error, ch.len_utf8());
                    continue;
                }
                let last = *self.nodes[tag].children.last().unwrap();
                if self.nodes[last].kind == Attribute && self.nodes[last].children.len() == 1 {
                    // With an inserted end, a boolean attribute includes trailing space.
                    self.nodes[last].range.end = self.pos;
                }
                // Insert a missing tag end. The unexpected token and any
                // following attribute-like text belong to the content.
                self.leaf(tag, Error, self.pos..self.pos);
                break (void, false);
            } else {
                let last = &self.nodes[*self.nodes[tag].children.last().unwrap()];
                let end = last.range.end;
                // An unterminated quoted value already has its own error. At
                // EOF Lezer adds a missing tag end, not another Element error.
                let open_quote = self.pos == self.source.len()
                    && last.kind == Attribute
                    && last
                        .children
                        .last()
                        .map(|id| &self.nodes[*id])
                        .is_some_and(|value| {
                            value.kind == AttributeValue
                                && value
                                    .children
                                    .last()
                                    .is_some_and(|id| self.nodes[*id].kind == Error)
                        });
                self.leaf(tag, Error, end..end);
                break (void, !open_quote);
            }
        };
        self.nodes[tag].range.end = self.nodes[*self.nodes[tag].children.last().unwrap()]
            .range
            .end;
        if self_closed {
            self.nodes[tag].kind = SelfClosingTag;
            self.nodes[element].range.end = self.nodes[tag].range.end;
            return;
        }
        self.foreign += usize::from(lexer::is_foreign(&name));
        *self.active.entry(name.clone()).or_default() += 1;
        self.elements.push(ElementContext {
            id: element,
            name,
            report_unclosed,
        });
        if let Some(raw) = raw {
            let name = match raw {
                ScriptText => "script",
                StyleText => "style",
                _ => "textarea",
            };
            let len = lexer::raw_end(self.rest(), name);
            self.consume(element, raw, len);
            if self.pos != self.source.len() {
                self.close_tag(name);
            }
        }
    }

    fn tag_name(&mut self, parent: usize, len: usize) {
        if len == 0 {
            self.leaf(parent, Error, self.pos..self.pos);
        } else {
            self.consume(parent, TagName, len);
        }
    }

    // Return true when attribute recovery leaves the rest of the tag as content.
    fn attribute(&mut self, parent: usize, len: usize) -> bool {
        let attr = self.start(parent, Attribute);
        let mut incomplete_tag = false;
        self.consume(attr, AttributeName, len);
        let space = lexer::space_len(self.rest());
        if self.rest()[space..].starts_with('=') {
            self.pos += space;
            self.consume(attr, Is, 1);
            self.pos += lexer::space_len(self.rest());
            if let Some(space) = space_before_recovered_value(self.rest()) {
                self.consume(attr, Error, 1);
                self.pos += space;
            }
            match self.rest().chars().next() {
                Some(quote @ ('\'' | '"')) => self.quoted(attr, quote),
                Some('<') => self.leaf(attr, Error, self.pos..self.pos),
                Some('=')
                    if {
                        let after = &self.rest()[1..];
                        after[lexer::space_len(after)..].starts_with('>')
                    } =>
                {
                    // A second `=` with no value before `>` belongs to text,
                    // after zero-width errors for the value and tag end.
                    self.leaf(attr, Error, self.pos..self.pos);
                    incomplete_tag = true;
                }
                _ => {
                    let len = lexer::unquoted_len(self.rest());
                    let kind = if len == 0 {
                        Error
                    } else {
                        UnquotedAttributeValue
                    };
                    self.consume(attr, kind, len);
                }
            }
        }
        self.nodes[attr].range.end = self.nodes[*self.nodes[attr].children.last().unwrap()]
            .range
            .end;
        incomplete_tag
    }

    fn quoted(&mut self, parent: usize, quote: char) {
        let value = self.start(parent, AttributeValue);
        self.pos += 1;
        loop {
            self.pos += lexer::prefix(self.rest(), |ch| ch != quote && ch != '&');
            if self.rest().starts_with('&') {
                self.reference(value);
            } else {
                if self.rest().starts_with(quote) {
                    self.pos += 1;
                } else {
                    self.leaf(value, Error, self.pos..self.pos);
                }
                break;
            }
        }
        self.nodes[value].range.end = self.pos;
    }

    fn close_tag(&mut self, name: &str) {
        while self
            .elements
            .last()
            .is_some_and(|parent| parent.name != name && lexer::implicitly_closed(&parent.name))
        {
            self.finish(self.pos, false);
        }
        let after_start = &self.rest()[2..];
        let name_len = lexer::name_len(after_start);
        let after_name = &after_start[name_len..];
        let space = lexer::space_len(after_name);
        let suffix = &after_name[space..];
        let end_len = if suffix.starts_with("/>") {
            2
        } else {
            usize::from(suffix.starts_with('>'))
        };
        if self.options.match_closing_tags && self.active.contains_key(name) {
            if name_len != 0
                && end_len == 0
                && self
                    .elements
                    .last()
                    .is_some_and(|parent| parent.name != name)
            {
                // The token cannot close an ancestor through this child.
                // Discard only '<' and scan the suffix as ordinary content.
                self.consume(self.parent(), Error, 1);
                return;
            }
            while self
                .elements
                .last()
                .is_some_and(|parent| parent.name != name)
            {
                self.finish(
                    self.pos,
                    !lexer::implicitly_closed(&self.elements.last().unwrap().name),
                );
            }
        }
        let matched = self
            .elements
            .last()
            .is_some_and(|parent| parent.name == name);
        let kind = if matched || !self.options.match_closing_tags {
            CloseTag
        } else {
            MismatchedCloseTag
        };
        let tag = self.start(self.parent(), kind);
        self.consume(tag, StartCloseTag, 2);
        self.tag_name(tag, name_len);
        self.pos += space;
        if end_len == 0 {
            self.leaf(tag, Error, self.pos..self.pos);
        } else {
            self.consume(tag, EndTag, end_len);
        }
        self.nodes[tag].range.end = self.pos;
        if matched {
            self.finish(self.pos, false);
        }
    }
}

// Keep a complete value after one unexpected token. If the value is not
// final, verify the remaining attributes before treating '<' as an error
// instead of the start of markup. Leave incomplete or ambiguous tails alone.
fn space_before_recovered_value(source: &str) -> Option<usize> {
    let stray = source.chars().next().filter(|ch| matches!(ch, '<' | '='))?;
    let rest = &source[1..];
    let space = lexer::space_len(rest);
    let value = &rest[space..];
    let len = match value.chars().next() {
        Some(quote @ ('\'' | '"')) if stray == '=' => complete_quoted_len(value, quote)?,
        _ => lexer::unquoted_len(value),
    };
    if len == 0 {
        return None;
    }
    let suffix = &value[len..];
    let end = &suffix[lexer::space_len(suffix)..];
    (at_tag_end(end) || attributes_reach_tag_end(suffix)).then_some(space)
}

fn at_tag_end(source: &str) -> bool {
    source.starts_with('>') || source.starts_with("/>")
}

fn attributes_reach_tag_end(source: &str) -> bool {
    // Bound extra lookahead for malformed or very long attribute lists.
    const LOOKAHEAD: usize = 4096;
    let mut rest = &source[..source.floor_char_boundary(LOOKAHEAD)];
    loop {
        rest = &rest[lexer::space_len(rest)..];
        if at_tag_end(rest) {
            return true;
        }
        let name = lexer::attribute_name_len(rest);
        if name == 0 {
            return false;
        }
        rest = &rest[name..];
        rest = &rest[lexer::space_len(rest)..];
        if let Some(after_equals) = rest.strip_prefix('=') {
            rest = &after_equals[lexer::space_len(after_equals)..];
            let len = match rest.chars().next() {
                Some(quote @ ('\'' | '"')) => complete_quoted_len(rest, quote).unwrap_or(0),
                _ => lexer::unquoted_len(rest),
            };
            if len == 0 {
                return false;
            }
            rest = &rest[len..];
        }
    }
}

fn complete_quoted_len(source: &str, quote: char) -> Option<usize> {
    let mut pos = 1;
    let mut references = lexer::References::default();
    loop {
        pos += lexer::prefix(&source[pos..], |ch| ch != quote && ch != '&');
        if source[pos..].starts_with('&') {
            pos = references.read(source, pos).1;
        } else {
            return source[pos..].starts_with(quote).then_some(pos + 1);
        }
    }
}
