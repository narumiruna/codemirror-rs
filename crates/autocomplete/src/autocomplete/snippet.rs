//! Snippet parsing and byte-coordinate insertion. See [`utf16`] for unit edits.

use std::{borrow::Cow, ops::Range};

use crate::{
    Assoc, Change, ChangeDesc, ChangeSet, EditError, EditorSelection, EditorState, LINE_SEPARATOR,
    MapMode, SelectionRange, Text, Transaction, line_projection::logical_editor_line_view,
};

pub mod utf16;

/// A parsed template with named, numbered, or anonymous fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snippet {
    lines: SnippetLines,
    stops: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum SnippetLines {
    Bytes(Vec<ByteLine>),
    Units(Vec<UnitLine>),
}

type ByteLine = SnippetLine<String, usize>;
type UnitLine = SnippetLine<Vec<u16>, isize>;

#[derive(Clone, Debug, Eq, PartialEq)]
struct SnippetLine<T, P> {
    text: T,
    fields: Vec<(usize, Range<P>)>,
}

#[derive(Debug)]
struct Field<'a> {
    id: usize,
    number: Option<&'a str>,
    name: String,
}

impl Field<'_> {
    fn order(&self) -> (u8, usize, &str) {
        match self.number {
            Some(number) => (0, number.len(), number),
            None => (1, self.id, ""),
        }
    }
}

impl Snippet {
    /// Parse `${name}`, `${1:default}`, `${1}`, or `${}` (also with `#`).
    /// Repeated numbers or nonempty names link fields. The text at each site
    /// is its own default. Numbered fields come first, then named or anonymous
    /// fields in template order. As in the pinned CodeMirror build, `${0}`
    /// has number `1_000_000_000` and links to that number. Escape braces with `\`.
    pub fn parse(template: &str) -> Self {
        let mut fields: Vec<Field<'_>> = Vec::new();
        let mut lines = Vec::new();
        let template = template.replace("\r\n", "\n");
        for mut line in template.split(['\r', '\n']) {
            let mut rendered = SnippetLine {
                text: String::new(),
                fields: Vec::new(),
            };
            while let Some(ch) = line.chars().next() {
                if matches!(ch, '$' | '#')
                    && let Some(body) = line[1..].strip_prefix('{')
                    && let Some(matched) = marker(body.as_bytes())
                {
                    let name = body[matched.name].replace("\\{", "{").replace("\\}", "}");
                    let number = (matched.digits > 0).then(|| {
                        match body[..matched.digits].trim_start_matches('0') {
                            "" => "1000000000",
                            number => number,
                        }
                    });
                    let existing = fields.iter().rfind(|field| {
                        if number.is_some() {
                            field.number == number
                        } else {
                            !name.is_empty() && field.name == name
                        }
                    });
                    let start = rendered.text.len();
                    rendered.text.push_str(&name);
                    let id = if let Some(field) = existing {
                        field.id
                    } else {
                        let field = Field {
                            id: fields.len(),
                            number,
                            name,
                        };
                        let index = fields.partition_point(|other| other.order() < field.order());
                        let id = field.id;
                        fields.insert(index, field);
                        id
                    };
                    rendered.fields.push((id, start..rendered.text.len()));
                    line = &body[matched.len..];
                } else if ch == '\\' && matches!(line.as_bytes().get(1), Some(b'{' | b'}')) {
                    rendered.text.push(char::from(line.as_bytes()[1]));
                    line = &line[2..];
                } else {
                    rendered.text.push(ch);
                    line = &line[ch.len_utf8()..];
                }
            }
            lines.push(rendered);
        }
        let mut order = vec![0; fields.len()];
        for (index, field) in fields.iter().enumerate() {
            order[field.id] = index;
        }
        for line in &mut lines {
            for (id, _) in &mut line.fields {
                *id = order[*id];
            }
        }
        Self {
            lines: SnippetLines::Bytes(lines),
            stops: fields.len(),
        }
    }

    /// Build a transaction and, for templates with more than one field, a
    /// session in the resulting document. The transaction selects every
    /// occurrence of the first field. If `range.end` is the start of the main
    /// selection, expand the replacement to its end. Discard the session if
    /// a transaction filter changes the insertion.
    ///
    /// Use the insertion line's indentation on each subsequent line, with
    /// one `indent_unit` for each leading tab. Without a nonempty configured
    /// separator, a lone CR starts a new logical line in a raw document.
    /// Insert template breaks as LF without rewriting the surrounding text.
    /// In documents with stored lines or a nonempty configured separator,
    /// inherited CR and LF stay line content, even next to a template break.
    /// See [`Self::insert_with_line_ending`] for UTF-16 template restrictions.
    pub fn insert(
        &self,
        state: &EditorState,
        range: Range<usize>,
        indent_unit: &str,
    ) -> Result<(Transaction, Option<SnippetSession>), EditError> {
        self.insert_with_line_ending(state, range, indent_unit, "\n")
    }

    /// Like [`Self::insert`], but use the specified LF or CRLF line ending.
    /// The CRLF option uses raw line endings instead of stored breaks.
    /// For a template from [`Self::parse_utf16`], return `InvalidRange` if a
    /// rendered line has a lone surrogate, or `InvalidSelection` if a field
    /// boundary falls outside its line or inside a surrogate pair.
    pub fn insert_with_line_ending(
        &self,
        state: &EditorState,
        mut range: Range<usize>,
        indent_unit: &str,
        line_ending: &str,
    ) -> Result<(Transaction, Option<SnippetSession>), EditError> {
        if !matches!(line_ending, "\n" | "\r\n") {
            return Err(EditError::InvalidRange);
        }
        let text = state.text();
        text.slice(range.clone()).ok_or(EditError::InvalidRange)?;
        let selected = state.selection().main().range();
        if range.end == selected.start {
            range.end = selected.end;
        }
        let lines = match &self.lines {
            SnippetLines::Bytes(lines) => Cow::Borrowed(lines.as_slice()),
            SnippetLines::Units(lines) => {
                Cow::Owned(lines.iter().map(to_byte_line).collect::<Result<_, _>>()?)
            }
        };
        let line_view = if lines.len() > 1 {
            logical_editor_line_view(&state.context())?
        } else {
            None
        };
        let line = line_view
            .as_ref()
            .unwrap_or(text)
            .line_at(range.start)
            .ok_or(EditError::InvalidRange)?;
        let base =
            &line.text[..line.text.len() - line.text.trim_start_matches(js_whitespace).len()];
        let store_lines = line_ending == "\n"
            && lines.len() > 1
            && (text.has_explicit_lines()
                || state
                    .context()
                    .facet(&LINE_SEPARATOR)?
                    .as_deref()
                    .is_some_and(|separator| !separator.is_empty()));
        let mut fields = vec![Vec::new(); self.stops];
        let mut sites = Vec::new();
        let mut output = String::new();
        let mut stored_lines = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                output.push_str(line_ending);
            }
            let offset = output.len();
            let start = range
                .start
                .checked_add(offset)
                .ok_or(EditError::InvalidRange)?;
            let (base, tabs) = if index == 0 {
                ("", 0)
            } else {
                (
                    base,
                    line.text.bytes().take_while(|&byte| byte == b'\t').count(),
                )
            };
            output.push_str(base);
            for _ in 0..tabs {
                output.push_str(indent_unit);
            }
            output.push_str(&line.text[tabs..]);
            if store_lines {
                stored_lines.push(offset..output.len());
            }
            range
                .start
                .checked_add(output.len())
                .ok_or(EditError::InvalidRange)?;
            let position = |pos: usize| {
                start + base.len() + pos.min(tabs) * indent_unit.len() + pos.saturating_sub(tabs)
            };
            for (field, site) in &line.fields {
                let field = *field;
                let occurrences = &mut fields[field];
                if self.stops > 1 {
                    sites.push((field, occurrences.len()));
                }
                occurrences.push(position(site.start)..position(site.end));
            }
        }
        let change = if store_lines {
            // The template supplies the breaks. Do not parse the indentation
            // or combine a leading break with a CR before the insertion.
            let lines: Vec<_> = stored_lines.into_iter().map(|line| &output[line]).collect();
            Change::from_text(range, Text::from_lines(&lines))
        } else {
            Change::new(range, output)
        };
        let changes = ChangeSet::single(change)?;
        let length = changes.desc(text.len())?.new_length();
        let mut transaction = Transaction::new(changes).with_scroll_into_view();
        if let Some(first) = fields.first() {
            transaction = transaction.with_selection(field_selection(first));
        }
        let session = (fields.len() > 1).then_some(SnippetSession {
            fields,
            sites,
            active: Some(0),
            length,
        });
        Ok((transaction, session))
    }
}

fn to_byte_line(line: &UnitLine) -> Result<ByteLine, EditError> {
    let text = String::from_utf16(&line.text).map_err(|_| EditError::InvalidRange)?;
    let mut offsets = vec![None; line.text.len() + 1];
    let mut unit = 0;
    for (byte, ch) in text.char_indices() {
        offsets[unit] = Some(byte);
        unit += ch.len_utf16();
    }
    offsets[unit] = Some(text.len());
    let byte_at = |pos| {
        usize::try_from(pos)
            .ok()
            .and_then(|pos| offsets.get(pos).copied().flatten())
            .ok_or(EditError::InvalidSelection)
    };
    let fields = line
        .fields
        .iter()
        .map(|(id, range)| Ok((*id, byte_at(range.start)?..byte_at(range.end)?)))
        .collect::<Result<_, EditError>>()?;
    Ok(ByteLine { text, fields })
}

fn js_whitespace(ch: char) -> bool {
    ch == '\u{feff}' || (ch != '\u{85}' && ch.is_whitespace())
}

struct Marker {
    digits: usize,
    name: Range<usize>,
    len: usize,
}

// Input starts after `${` or `#{`. The returned length includes the closing brace.
// Only ASCII units are syntax; all others remain in the original name slice.
fn marker<T: Copy + Into<u16>>(body: &[T]) -> Option<Marker> {
    let syntax = |unit: T| u8::try_from(unit.into()).ok();
    let digits = body
        .iter()
        .take_while(|&&unit| syntax(unit).is_some_and(|b| b.is_ascii_digit()))
        .count();
    if digits > 0 {
        let name_start = match body.get(digits).copied().and_then(syntax) {
            Some(b'}') => Some(digits),
            Some(b':') => Some(digits + 1),
            _ => None,
        };
        if let Some(start) = name_start
            && let Some((end, Some(b'}'))) = body
                .iter()
                .copied()
                .map(syntax)
                .enumerate()
                .skip(start)
                .find(|(_, byte)| matches!(byte, Some(b'{' | b'}')))
        {
            return Some(Marker {
                digits,
                name: start..end,
                len: end + 1,
            });
        }
    }
    let mut units = body.iter().copied().map(syntax).enumerate().peekable();
    let mut closing = None;
    while let Some((index, byte)) = units.next() {
        match byte {
            Some(b'{') => break,
            Some(b'}') => {
                closing = Some(index);
                break;
            }
            Some(b'\\') => match units.peek() {
                Some(&(at, Some(b'}'))) => {
                    closing = Some(at);
                    units.next();
                }
                Some((_, Some(b'{'))) => {
                    units.next();
                }
                _ => {}
            },
            _ => {}
        }
    }
    closing.map(|end| Marker {
        digits: 0,
        name: 0..end,
        len: end + 1,
    })
}

/// Byte ranges in the document after inserting a snippet. Each field can
/// have multiple occurrences. Select all occurrences to edit them together
/// with [`EditorState::replace_selection`]. Single-range edits are not mirrored.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SnippetSession {
    fields: Vec<Vec<Range<usize>>>,
    // (Field, occurrence) pairs in template order, not tab order.
    sites: Vec<(usize, usize)>,
    active: Option<usize>,
    length: usize,
}

impl SnippetSession {
    /// Field occurrences in tab order. Empty after the session ends.
    pub fn fields(&self) -> &[Vec<Range<usize>>] {
        &self.fields
    }

    /// A zero-based index into [`Self::fields`], or `None` after the session ends.
    pub fn active_field(&self) -> Option<usize> {
        self.active
    }

    /// Select the next field. Moving to the last field ends the session.
    pub fn next_field(&mut self) -> Option<EditorSelection> {
        self.select_field(self.active? + 1)
    }

    /// Select the previous field, or return `None` if already at the first.
    pub fn previous_field(&mut self) -> Option<EditorSelection> {
        self.select_field(self.active?.checked_sub(1)?)
    }

    pub(super) fn select_field_at(&mut self, position: usize) -> Option<EditorSelection> {
        let active = self.active?;
        let &(field, _) = self.sites.iter().find(|&&(field, site)| {
            let range = &self.fields[field][site];
            range.start <= position && position <= range.end
        })?;
        if field == active {
            return None;
        }
        self.select_field(field)
    }

    fn select_field(&mut self, field: usize) -> Option<EditorSelection> {
        let selection = field_selection(self.fields.get(field)?);
        if field + 1 == self.fields.len() {
            self.clear();
        } else {
            self.active = Some(field);
        }
        Some(selection)
    }

    pub fn clear(&mut self) {
        self.active = None;
        self.fields.clear();
        self.sites.clear();
    }

    /// Map ranges through an applied change description. Pass the explicit
    /// selection, if any, in the new document's coordinates. An edit that
    /// deletes a field boundary or a selection outside the active field ends
    /// the session. Return whether the session is still active.
    pub fn update(
        &mut self,
        changes: &ChangeDesc,
        selection: Option<&EditorSelection>,
    ) -> Result<bool, EditError> {
        let Some(active) = self.active else {
            return Ok(false);
        };
        if changes.length() != self.length {
            return Err(EditError::MismatchedLength);
        }
        if !changes.is_empty() {
            let map = |range: &Range<usize>| {
                let start = changes.map_pos(range.start, Assoc::Before, MapMode::TrackDel)?;
                let end = changes.map_pos(range.end, Assoc::After, MapMode::TrackDel)?;
                Some(start..end)
            };
            let fields: Option<Vec<Vec<_>>> = self
                .fields
                .iter()
                .map(|field| field.iter().map(map).collect())
                .collect();
            let Some(fields) = fields else {
                self.clear();
                return Ok(false);
            };
            self.fields = fields;
            self.length = changes.new_length();
        }
        if let Some(selection) = selection
            && !selection.ranges().iter().all(|selected| {
                let selected = selected.range();
                self.fields[active]
                    .iter()
                    .any(|field| field.start <= selected.start && field.end >= selected.end)
            })
        {
            self.clear();
            return Ok(false);
        }
        Ok(true)
    }
}

fn field_selection(sites: &[Range<usize>]) -> EditorSelection {
    let ranges = sites
        .iter()
        .map(|range| SelectionRange::new(range.start, range.end))
        .collect();
    EditorSelection::new(ranges, 0).expect("each field has at least one occurrence")
}
