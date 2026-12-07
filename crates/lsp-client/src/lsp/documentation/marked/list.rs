//! Marked computes the indentation of each item from its own marker, then
//! tokenizes every item after trimming the final one and deciding list looseness.
use super::{rules::block as r, *};
pub(super) struct List {
    pub(super) raw: U,
    pub(super) start: Option<u32>,
    pub(super) loose: bool,
    pub(super) items: Vec<(Option<bool>, Vec<Block>)>,
}
fn marker(line: &[u16]) -> Option<(usize, usize)> {
    let spaces = line.iter().take(3).take_while(|&&u| u == 32).count();
    let s = &line[spaces..];
    let n = if matches!(s.first(), Some(42 | 43 | 45)) {
        1
    } else {
        let d = s
            .iter()
            .take(9)
            .take_while(|u| matches!(u, 48..=57))
            .count();
        if d == 0 || !matches!(s.get(d), Some(41 | 46)) {
            return None;
        }
        d + 1
    };
    matches!(s.get(n), None | Some(9 | 32)).then_some((spaces, spaces + n))
}
fn line(s: &[u16]) -> (&[u16], usize) {
    let n = s.iter().position(|&u| u == 10).unwrap_or(s.len());
    (&s[..n], (n + 1).min(s.len()))
}
fn tabs(s: &[u16]) -> U {
    let mut out = U::new();
    for &u in s {
        if u == 9 {
            out.extend([32; 4]);
        } else {
            out.push(u);
        }
    }
    out
}
fn start(s: &[u16], indent: usize) -> Option<&[u16]> {
    let spaces = s.iter().take_while(|&&u| u == 32).count();
    (spaces < indent && spaces <= 3).then(|| &s[spaces..])
}
fn hr(s: &[u16]) -> bool {
    matches!(s.first(), Some(42 | 45 | 95))
        && s.iter().all(|&u| u == 32 || u == s[0])
        && s.iter().filter(|u| **u != 32).count() >= 3
}
fn block(s: &[u16]) -> bool {
    s.starts_with(&[96; 3]) || s.starts_with(&[126; 3]) || s.first() == Some(&35) || hr(s)
}
fn html(s: &[u16]) -> bool {
    s.starts_with(&[60, 33, 45, 45])
        || (s.first() == Some(&60)
            && matches!(s.get(1), Some(65..=90 | 97..=122))
            && s.iter()
                .take_while(|&&u| !matches!(u, 0x2028 | 0x2029))
                .any(|&u| u == 62))
}
pub(super) fn parse(
    src: &[u16],
    bull: &[u16],
    lexer: &mut Lexer,
    depth: usize,
) -> Result<Option<(usize, List)>> {
    let bull = trim(bull);
    let end_marker = bull.last();
    let start_num = (bull.len() > 1).then(|| {
        bull[..bull.len() - 1]
            .iter()
            .fold(0u32, |n, u| n * 10 + u32::from(u - 48))
    });
    let mut pos = 0;
    let mut items = Vec::new();
    let mut loose = false;
    let mut prev_blank = false;
    while pos < src.len() {
        let begin = pos;
        let (first, width) = line(&src[pos..]);
        let Some((_, n)) = marker(first) else {
            break;
        };
        if first[..n].last() != end_marker || cap(&r::HR, &src[pos..])?.is_some() {
            break;
        }
        pos += width;
        let tail = &first[n..];
        let t = tail.iter().take_while(|&&u| u == 9).count();
        let mut prev = vec![32; t * 3];
        prev.extend(&tail[t..]);
        let mut blank = trim(&prev).is_empty();
        let padding = if blank {
            1
        } else {
            let p = tail.iter().take_while(|&&u| u == 32).count();
            if p > 4 { 1 } else { p }
        };
        let indent = n + padding;
        let mut text = if blank {
            U::new()
        } else {
            prev[padding..].to_vec()
        };
        let (next, w) = line(&src[pos..]);
        if blank && next.iter().all(|u| matches!(u, 32 | 9)) {
            pos += w;
        } else {
            while pos < src.len() {
                let (raw, w) = line(&src[pos..]);
                if let Some(start) = start(raw, indent)
                    && (block(start) || html(start) || marker(start).is_some_and(|(n, _)| n == 0))
                {
                    break;
                }
                let expanded = tabs(raw);
                let first = expanded.iter().position(|&u| u != 32);
                let is_blank = trim(raw).is_empty();
                if first.is_some_and(|p| p >= indent) || is_blank {
                    join_line(&mut text, expanded.get(indent..).unwrap_or_default());
                } else {
                    if blank
                        || tabs(&prev)
                            .iter()
                            .position(|&u| u != 32)
                            .is_some_and(|p| p >= 4)
                        || start(&prev, indent).is_some_and(block)
                    {
                        break;
                    }
                    join_line(&mut text, raw);
                }
                blank |= is_blank;
                pos += w;
                prev = expanded.get(indent..).unwrap_or_default().to_vec();
            }
        }
        loose |= prev_blank;
        let raw = end(&src[begin..pos], |u| matches!(u, 9 | 32));
        prev_blank = raw
            .strip_suffix(&[10])
            .is_some_and(|s| end(s, |u| matches!(u, 9 | 32)).ends_with(&[10]));
        let checked = match text.get(..4) {
            Some([91, u @ (32 | 88 | 120), 93, 32]) => Some(*u != 32),
            _ => None,
        };
        if checked.is_some() {
            let p = text[3..].iter().take_while(|&&u| u == 32).count() + 3;
            text.drain(..p);
        }
        items.push((checked, text));
    }
    if items.is_empty() {
        return Ok(None);
    }
    let len = end(&src[..pos], space).len();
    let last = &mut items.last_mut().unwrap().1;
    last.truncate(end(last, space).len());
    let items = items
        .into_iter()
        .map(|(checked, text)| {
            let mut tokens = Vec::new();
            block::lex(&text, &mut tokens, lexer, false, false, depth)?;
            loose |= tokens.iter().any(|t| matches!(t, Block::Space(true)));
            Ok((checked, tokens))
        })
        .collect::<Result<_>>()?;
    Ok(Some((
        len,
        List {
            raw: src[..len].to_vec(),
            start: start_num,
            loose,
            items,
        },
    )))
}
impl Renderer<'_> {
    pub(super) fn list(&mut self, list: &List) -> Result<()> {
        match list.start {
            Some(1) => self.html("<ol>\n"),
            Some(n) => self.html(&format!("<ol start=\"{n}\">\n")),
            None => self.html("<ul>\n"),
        }
        for (checked, tokens) in &list.items {
            self.html("<li>");
            let mut remaining = tokens.as_slice();
            if let Some(check) = checked {
                if list.loose {
                    self.html("<p>");
                }
                self.html("<input ");
                if *check {
                    self.html("checked=\"\" ");
                }
                self.html("disabled=\"\" type=\"checkbox\"> ");
                if list.loose {
                    if let Some((Block::Text(s), rest)) = remaining.split_first() {
                        self.html("\n");
                        self.line(s)?;
                        remaining = rest;
                    }
                    self.html("</p>\n");
                }
            }
            self.blocks(remaining, list.loose)?;
            self.html("</li>\n");
        }
        self.html(if list.start.is_some() {
            "</ol>\n"
        } else {
            "</ul>\n"
        });
        Ok(())
    }
}
