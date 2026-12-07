//! Block token admission and definition collection, in the pin's priority order.
use super::{rules::block as r, *};

pub(super) fn lex(
    mut s: &[u16],
    tokens: &mut Vec<Block>,
    lexer: &mut Lexer,
    mut top: bool,
    mut continuation: bool,
    depth: usize,
) -> Result<()> {
    // Bound aggregate retokenization, not only the size of the original input.
    lexer.block_units += s.len();
    if depth >= MAX_DEPTH || lexer.block_units > 16 << 20 {
        return Err(MarkdownError);
    }
    while !s.is_empty() {
        let len;
        let kind;
        if let Some(m) = cap(&r::NEWLINE, s)?.filter(|m| !group(m, 0).is_empty()) {
            let raw = group(&m, 0);
            len = raw.len();
            if len == 1
                && let Some(t) = tokens.last_mut()
            {
                match t {
                    Block::Quote(raw, _) => raw.push(10),
                    Block::List(l) => l.raw.push(10),
                    _ => (),
                }
                s = &s[1..];
                continue;
            }
            kind = Block::Space(raw.iter().filter(|&&u| u == 10).count() >= 2);
        } else if let Some(m) = cap(&r::CODE, s)? {
            let raw = group(&m, 0);
            // The pin's indent removal uses ECMAScript multiline anchors,
            // including a start after U+2028 or U+2029 inside a code line.
            let mut text = U::new();
            for line in raw.split_inclusive(|&u| matches!(u, 10 | 0x2028 | 0x2029)) {
                let spaces = line.iter().take(4).take_while(|&&u| u == 32).count();
                text.extend(&line[spaces + usize::from(spaces == 0 && line.first() == Some(&9))..]);
            }
            text.truncate(end(&text, |u| u == 10).len());
            len = raw.len();
            if merge(tokens, &text, lexer) {
                s = &s[len..];
                continue;
            }
            kind = Block::Code(None, text);
        } else if let Some(m) = cap(&r::FENCES, s)? {
            let raw = group(&m, 0);
            len = raw.len();
            let info = unquote(trim(group(&m, 2)))?;
            let n = raw.iter().take_while(|&&u| space(u)).count();
            let mut text = U::new();
            for (i, line) in group(&m, 3).split(|&u| u == 10).enumerate() {
                if i > 0 {
                    text.push(10);
                }
                let skip = if raw[n..].starts_with(&[96, 96, 96])
                    && line.iter().take_while(|&&u| space(u)).count() >= n
                {
                    n
                } else {
                    0
                };
                text.extend(&line[skip..]);
            }
            kind = Block::Code(Some(info), text);
        } else if let Some(m) = cap(&r::HEADING, s)? {
            len = group(&m, 0).len();
            let mut text = trim(group(&m, 2));
            let stripped = end(text, |u| u == 35);
            if stripped.is_empty() || stripped.last() == Some(&32) {
                text = trim(stripped);
            }
            kind = Block::Heading(group(&m, 1).len(), lexer.enqueue(text.to_vec()));
        } else if let Some(m) = cap(&r::HR, s)? {
            len = end(group(&m, 0), |u| u == 10).len();
            kind = Block::Hr;
        } else if let Some(m) = cap(&r::BLOCKQUOTE, s)? {
            (len, kind) = quote(group(&m, 0), lexer, depth + 1, &mut top)?;
        } else if let Some(m) = cap(&r::LIST, s)?
            && let Some((n, list)) = list::parse(s, group(&m, 1), lexer, depth + 1)?
        {
            len = n;
            kind = Block::List(list);
            // Each child blockTokens call resets lexer.state.top on return.
            top = true;
        } else if let Some(m) = cap(&r::HTML, s)? {
            let raw = group(&m, 0);
            len = raw.len();
            kind = Block::Html(raw.to_vec());
        } else if let Some(m) = cap(&r::DEF, s)? {
            let raw = group(&m, 0);
            len = raw.len();
            if !merge(tokens, raw, lexer) {
                let href = group(&m, 2);
                let title = group(&m, 3);
                lexer.links.entry(key(group(&m, 1))).or_insert((
                    unquote(
                        href.strip_prefix(&[60])
                            .and_then(|s| s.strip_suffix(&[62]))
                            .unwrap_or(href),
                    )?,
                    unquote(if title.len() > 1 {
                        &title[1..title.len() - 1]
                    } else {
                        title
                    })?,
                ));
            }
            s = &s[len..];
            continue;
        } else if let Some(m) = cap(&r::TABLE, s)?
            && let Some(table) = table(&m, lexer)?
        {
            len = group(&m, 0).len();
            kind = table;
        } else if let Some(m) = cap(&r::LHEADING, s)? {
            len = group(&m, 0).len();
            kind = Block::Heading(
                if group(&m, 2)[0] == 61 { 1 } else { 2 },
                lexer.enqueue(group(&m, 1).to_vec()),
            );
        } else if top && let Some(m) = cap(&r::PARAGRAPH, s)? {
            len = group(&m, 0).len();
            let text = group(&m, 1);
            let merge_prev = continuation;
            continuation = false;
            if merge_prev && matches!(tokens.last(), Some(Block::Paragraph(_))) {
                merge(tokens, text, lexer);
                s = &s[len..];
                continue;
            }
            kind = Block::Paragraph(lexer.enqueue(text.to_vec()));
        } else {
            let m = cap(&r::TEXT, s)?.ok_or(MarkdownError)?;
            let text = group(&m, 0);
            len = text.len();
            if matches!(tokens.last(), Some(Block::Text(_))) {
                merge(tokens, text, lexer);
                s = &s[len..];
                continue;
            }
            kind = Block::Text(lexer.enqueue(text.to_vec()));
        }
        if len == 0 {
            return Err(MarkdownError);
        }
        tokens.push(kind);
        s = &s[len.min(s.len())..];
    }
    Ok(())
}
fn merge(tokens: &[Block], line: &[u16], lexer: &mut Lexer) -> bool {
    if let Some(Block::Paragraph(index) | Block::Text(index)) = tokens.last() {
        join_line(&mut lexer.queue[*index], line);
        true
    } else {
        false
    }
}
fn quote(raw: &[u16], lexer: &mut Lexer, depth: usize, top: &mut bool) -> Result<(usize, Block)> {
    if depth >= MAX_DEPTH {
        return Err(MarkdownError);
    }
    let mut remaining = end(raw, |u| u == 10).to_vec();
    let mut tokens = Vec::new();
    let mut consumed = U::new();
    loop {
        let newline = |&u: &u16| u == 10;
        let mut lines = remaining.split(newline).peekable();
        while lines.peek().is_some() {
            let mut saw = false;
            let mut current = U::new();
            let mut first = true;
            while let Some(&line) = lines.peek() {
                let indent = line.iter().take(3).take_while(|&&u| u == 32).count();
                let marker = line.get(indent) == Some(&62);
                if saw && !marker {
                    break;
                }
                if !first {
                    current.push(10);
                }
                current.extend(line);
                lines.next();
                saw |= marker;
                first = false;
            }
            if !consumed.is_empty() {
                consumed.push(10);
            }
            let text = quote_body(&current)?;
            consumed.extend(current);
            lex(&text, &mut tokens, lexer, true, true, depth)?;
            if lines.peek().is_none() {
                return Ok((consumed.len(), Block::Quote(consumed, tokens)));
            }
            if let Some(last) = tokens.last_mut() {
                match last {
                    Block::Code(..) => return Ok((consumed.len(), Block::Quote(consumed, tokens))),
                    Block::Quote(..) | Block::List(_) => {
                        // Re-lex the last container together with its lazy continuation.
                        let raw = match &*last {
                            Block::Quote(s, _) => s,
                            Block::List(l) => &l.raw,
                            _ => unreachable!(),
                        };
                        consumed.truncate(consumed.len().saturating_sub(raw.len()));
                        let mut nested = raw.clone();
                        for line in lines {
                            join_line(&mut nested, line);
                        }
                        if matches!(last, Block::Quote(..)) {
                            let m = cap(&r::BLOCKQUOTE, &nested)?.ok_or(MarkdownError)?;
                            let (_, k) = quote(group(&m, 0), lexer, depth + 1, top)?;
                            if let Block::Quote(s, _) = &k {
                                consumed.extend(s);
                            }
                            *last = k;
                            return Ok((consumed.len(), Block::Quote(consumed, tokens)));
                        }
                        let m = cap(&r::LIST, &nested)?.ok_or(MarkdownError)?;
                        let (n, l) = list::parse(&nested, group(&m, 1), lexer, depth + 1)?
                            .ok_or(MarkdownError)?;
                        *top = true;
                        consumed.extend(&l.raw);
                        *last = Block::List(l);
                        remaining = nested[n..].to_vec();
                        break;
                    }
                    _ => (),
                }
            }
        }
    }
}
grammar!(SETEXT_CONTINUATION, r"\n {0,3}((?:=+|-+) *)(?=\n|$)", "g");
grammar!(QUOTE_MARKER, r"^ {0,3}>[ \t]?", "gm");
fn quote_body(raw: &[u16]) -> Result<U> {
    let mut text = raw.to_vec();
    for (rule, setext) in [(&*SETEXT_CONTINUATION, true), (&*QUOTE_MARKER, false)] {
        let mut next = U::new();
        let mut pos = 0;
        while let Some(m) = scan(rule, &text, pos)? {
            next.extend(&text[pos..m.index()]);
            if setext {
                next.extend([10, 32, 32, 32, 32]);
                next.extend(group(&m, 1));
            }
            pos = m.index() + group(&m, 0).len();
        }
        next.extend(&text[pos..]);
        text = next;
    }
    Ok(text)
}
fn cells(line: &[u16]) -> Vec<U> {
    let mut raw = U::new();
    let mut slashes = 0;
    for &u in line {
        if u == 124 && slashes % 2 == 0 {
            raw.push(32);
        }
        raw.push(u);
        slashes = if u == 92 { slashes + 1 } else { 0 };
    }
    let mut cells = Vec::new();
    let mut start = 0;
    for (i, p) in raw.windows(2).enumerate() {
        if p == [32, 124] {
            cells.push(trim(&raw[start..i]));
            start = i + 2;
        }
    }
    cells.push(trim(&raw[start..]));
    if cells.first() == Some(&&[][..]) {
        cells.remove(0);
    }
    if cells.last() == Some(&&[][..]) {
        cells.pop();
    }
    cells
        .into_iter()
        .map(|s| {
            let mut out = U::new();
            for &u in s {
                if u == 124 && out.last() == Some(&92) {
                    out.pop();
                }
                out.push(u);
            }
            out
        })
        .collect()
}
fn table(m: &RegExpCaptures<'_>, lexer: &mut Lexer) -> Result<Option<Block>> {
    let line = group(m, 2);
    if !line.iter().any(|u| matches!(u, 58 | 124)) {
        return Ok(None);
    }
    let head = cells(group(m, 1));
    let line = end(line.strip_prefix(&[124]).unwrap_or(line), |u| u == 32);
    let align = line
        .strip_suffix(&[124])
        .unwrap_or(line)
        .split(|&u| u == 124)
        .map(|a| {
            let a = trim(a);
            match (a.first() == Some(&58), a.last() == Some(&58)) {
                (true, true) => CellAlign::Center,
                (true, false) => CellAlign::Left,
                (false, true) => CellAlign::Right,
                _ => CellAlign::Auto,
            }
        })
        .collect::<Vec<_>>();
    if head.len() != align.len() {
        return Ok(None);
    }
    let mut rows = vec![head.into_iter().map(|s| lexer.enqueue(s)).collect()];
    let body = group(m, 3);
    if !trim(body).is_empty() {
        let body = end(body, |u| matches!(u, 9 | 32));
        let lines = body.strip_suffix(&[10]).unwrap_or(body).split(|&u| u == 10);
        // Every padded cell emits at least <td></td> plus LF. Refuse
        // excessive expansion before allocating the missing cell slots.
        if lines.clone().count().saturating_mul(align.len())
            > (MAX_OUTPUT / 10).saturating_sub(lexer.queue.len())
        {
            return Err(MarkdownError);
        }
        for line in lines {
            let mut row = cells(line);
            row.resize(align.len(), U::new());
            rows.push(row.into_iter().map(|s| lexer.enqueue(s)).collect());
        }
    }
    Ok(Some(Block::Table(align, rows)))
}
