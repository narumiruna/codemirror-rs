//! Match the pinned snippet parser in JavaScript string coordinates.

use std::borrow::Cow;

use super::super::{Snippet, SnippetLines, UnitLine, marker};

struct Field {
    id: usize,
    number: Option<f64>,
    name: Vec<u16>,
}

pub(super) fn parse(template: &[u16]) -> Snippet {
    const CR: u16 = b'\r' as u16;
    const LF: u16 = b'\n' as u16;
    let mut keys = Vec::new();
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, &unit) in template.iter().enumerate() {
        if unit == CR || (unit == LF && (i == 0 || template[i - 1] != CR)) {
            lines.push(parse_line(&template[start..i], &mut keys));
        }
        if matches!(unit, CR | LF) {
            start = i + 1;
        }
    }
    lines.push(parse_line(&template[start..], &mut keys));
    let mut order = vec![0; keys.len()];
    for (index, field) in keys.iter().enumerate() {
        order[field.id] = index;
    }
    for line in &mut lines {
        for (id, _) in &mut line.fields {
            *id = order[*id];
        }
    }
    Snippet {
        lines: SnippetLines::Units(lines),
        stops: keys.len(),
    }
}

fn parse_line(line: &[u16], keys: &mut Vec<Field>) -> UnitLine {
    const DOLLAR: u16 = b'$' as u16;
    const HASH: u16 = b'#' as u16;
    const OPEN: u16 = b'{' as u16;
    let mut line = line.to_vec();
    let mut rendered = UnitLine {
        text: Vec::new(),
        fields: Vec::new(),
    };
    while let Some((start, matched)) = line.windows(2).enumerate().find_map(|(i, pair)| {
        if matches!(pair, [DOLLAR | HASH, OPEN]) {
            marker(&line[i + 2..]).map(|matched| (i, matched))
        } else {
            None
        }
    }) {
        let body = start + 2;
        let raw_name = line[body + matched.name.start..body + matched.name.end].to_vec();
        let name = unescape(&raw_name, |_| {});
        let len = name.len() as isize;
        let number = (matched.digits > 0).then(|| {
            // The matcher found only ASCII digits. Use JS Number precision for
            // field identity and ordering, including the special zero field.
            let digits = String::from_utf16(&line[body..body + matched.digits]).unwrap();
            let number = digits.parse::<f64>().unwrap();
            if number == 0.0 { 1e9 } else { number }
        });
        let field = field_id(keys, number, name);
        // Upstream searches the rewritten line again. If replacement makes an
        // earlier marker, later recorded positions can move before line start.
        let removed = if number.is_some() && !raw_name.is_empty() {
            3 + matched.digits as isize
        } else {
            2
        };
        for (_, range) in &mut rendered.fields {
            if range.start > start as isize {
                range.start -= removed;
                range.end -= removed;
            }
        }
        rendered
            .fields
            .push((field, start as isize..start as isize + len));
        line.splice(start..body + matched.len, raw_name);
    }
    rendered.text = unescape(&line, |index| {
        for (_, range) in &mut rendered.fields {
            if range.start > index as isize {
                range.start -= 1;
                range.end -= 1;
            }
        }
    });
    rendered
}

fn field_id(keys: &mut Vec<Field>, number: Option<f64>, name: Vec<u16>) -> usize {
    if let Some(field) = keys.iter().rfind(|field| match number {
        Some(_) => field.number == number,
        None => !name.is_empty() && field.name == name,
    }) {
        return field.id;
    }
    let id = keys.len();
    let at = number.map_or(id, |number| {
        keys.partition_point(|field| field.number.is_some_and(|other| other < number))
    });
    keys.insert(at, Field { id, number, name });
    id
}

fn unescape(text: &[u16], mut escaped: impl FnMut(usize)) -> Vec<u16> {
    const BACKSLASH: u16 = b'\\' as u16;
    const OPEN: u16 = b'{' as u16;
    const CLOSE: u16 = b'}' as u16;
    text.iter()
        .copied()
        .enumerate()
        .filter_map(|(i, unit)| {
            if unit == BACKSLASH && matches!(text.get(i + 1), Some(&OPEN | &CLOSE)) {
                escaped(i);
                None
            } else {
                Some(unit)
            }
        })
        .collect()
}

pub(super) fn unit_lines(snippet: &Snippet) -> Cow<'_, [UnitLine]> {
    match &snippet.lines {
        SnippetLines::Units(lines) => Cow::Borrowed(lines),
        SnippetLines::Bytes(lines) => Cow::Owned(
            lines
                .iter()
                .map(|line| {
                    let (mut byte, mut unit) = (0, 0);
                    let fields = line
                        .fields
                        .iter()
                        .map(|(field, site)| {
                            unit += line.text[byte..site.start].encode_utf16().count() as isize;
                            let start = unit;
                            unit += line.text[site.clone()].encode_utf16().count() as isize;
                            byte = site.end;
                            (*field, start..unit)
                        })
                        .collect();
                    UnitLine {
                        text: line.text.encode_utf16().collect(),
                        fields,
                    }
                })
                .collect(),
        ),
    }
}
