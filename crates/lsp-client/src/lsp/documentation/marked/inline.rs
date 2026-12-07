//! Inline tokens are read only after block definitions are known. Mask syntax
//! inside references, escapes, code, links and tags before pairing delimiters.
use super::{rules::inline as r, *};

grammar!(LETTER_OR_NUMBER, r"[\p{L}\p{N}]", "uy");

pub(super) struct Inline<'a> {
    links: &'a Links,
    output: Output,
    in_link: bool,
    raw: bool,
}
impl<'a> Inline<'a> {
    pub(super) fn new(links: &'a Links, output: Output) -> Self {
        Self {
            links,
            output,
            in_link: false,
            raw: false,
        }
    }
    fn mask(&self, src: &[u16]) -> Result<U> {
        let mut masked = src.to_vec();
        for (re, mode) in [
            (&*r::REFLINK_SEARCH, 0),
            (&*r::ANY_PUNCTUATION, 1),
            (&*r::BLOCK_SKIP, 2),
        ] {
            if mode == 0 && self.links.is_empty() {
                continue;
            }
            let mut pos = 0;
            while let Some(m) = scan(re, &masked, pos)? {
                let raw = group(&m, 0);
                let i = m.index();
                pos = i + raw.len();
                if mode == 0
                    && !self.links.contains_key(
                        &raw[raw.iter().rposition(|&u| u == 91).unwrap() + 1..raw.len() - 1],
                    )
                {
                    continue;
                }
                if mode == 1 {
                    masked.splice(i..pos, [43, 43]);
                } else {
                    masked[i] = 91;
                    masked[i + 1..pos - 1].fill(97);
                    masked[pos - 1] = 93;
                }
            }
        }
        Ok(masked)
    }
    pub(super) fn render(
        &mut self,
        src: &[u16],
        out: &mut U,
        plain: bool,
        depth: usize,
    ) -> Result<()> {
        if depth >= MAX_DEPTH {
            return Err(MarkdownError);
        }
        let masked = if src.iter().any(|u| matches!(u, 42 | 95)) {
            self.mask(src)?
        } else {
            U::new()
        };
        let mut s = src;
        let mut prev = None;
        // Marked merges adjacent text tokens before escaping (but not escapes).
        let mut pending = U::new();
        let mut literal = false;
        while !s.is_empty() {
            if out.len() > MAX_OUTPUT {
                return Err(MarkdownError);
            }
            let last = prev.take();
            let mut used = 0;
            macro_rules! flush {
                () => {{
                    self.flush(out, &mut pending, literal, plain);
                }};
            }
            if s[0] == 92
                && let Some(m) = cap(&r::ESCAPE, s)?
            {
                flush!();
                let text = group(&m, 1);
                if plain {
                    out.extend(text);
                } else {
                    escape(out, text, false);
                }
                used = 2;
            } else if s[0] == 60
                && let Some(m) = cap(&r::TAG, s)?
            {
                flush!();
                let tag = group(&m, 0);
                used = tag.len();
                if self.output == Output::NativeLayout && !plain {
                    escape(out, tag, true);
                } else {
                    out.extend(tag);
                }
                if tag.get(..3).is_some_and(|x| eq_i(x, "<a ")) {
                    self.in_link = true;
                } else if tag.get(..4).is_some_and(|x| eq_i(x, "</a>")) {
                    self.in_link = false;
                }
                let close = tag.get(1) == Some(&47);
                let name = &tag[1 + usize::from(close)..];
                let n = name
                    .iter()
                    .position(|&u| space(u) || u == 62)
                    .unwrap_or(name.len());
                if ["code", "pre", "script", "kbd"]
                    .iter()
                    .any(|x| eq_i(&name[..n], x))
                {
                    self.raw = !close;
                }
            } else if matches!(s[0], 33 | 91) {
                let explicit = cap(&r::LINK, s)?.map(|m| direct(&m)).transpose()?.flatten();
                let link = if let Some(link) = explicit {
                    Some(link)
                } else {
                    let m = match cap(&r::REFLINK, s)? {
                        Some(m) => Some(m),
                        None => cap(&r::NOLINK, s)?,
                    };
                    if let Some(m) = m {
                        let label = group(&m, 1);
                        let id = m.get(2).filter(|s| !s.is_empty()).unwrap_or(label);
                        if let Some((href, title)) = self.links.get(&key(id)) {
                            Some(Link {
                                len: group(&m, 0).len(),
                                label,
                                href: href.clone(),
                                title: title.clone(),
                            })
                        } else {
                            if pending.is_empty() {
                                literal = false;
                            }
                            pending.push(s[0]);
                            used = 1;
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some(link) = link {
                    flush!();
                    used = link.len;
                    let image = s[0] == 33;
                    let label = unbracket(link.label);
                    self.in_link = true;
                    let mut body = U::new();
                    self.render(&label, &mut body, image, depth + 1)?;
                    self.in_link = false;
                    if plain {
                        out.extend(label);
                    } else {
                        if image && self.output == Output::NativeLayout {
                            // Never interpolate peer text into an alt attribute in the
                            // native projection. Images have no native resource route.
                            escape(out, &body, false);
                        } else {
                            anchor(out, image, &link.href, &link.title, &body);
                        }
                    }
                }
            }
            if used == 0
                && matches!(s[0], 42 | 95)
                && let Some((n, width)) = emphasis(s, &masked, last)?
            {
                flush!();
                let text = &s[width..n - width];
                let tag = if width == 1 { "em" } else { "strong" };
                self.container(out, plain, tag, text, depth)?;
                used = n;
            } else if used == 0
                && s[0] == 96
                && let Some(m) = cap(&r::CODE, s)?
            {
                flush!();
                let mut text = group(&m, 2).to_vec();
                for u in &mut text {
                    if *u == 10 {
                        *u = 32;
                    }
                }
                let text = if text.starts_with(&[32])
                    && text.ends_with(&[32])
                    && text.iter().any(|&u| u != 32)
                {
                    &text[1..text.len() - 1]
                } else {
                    &text
                };
                if plain {
                    out.extend(text);
                } else {
                    append(out, "<code>");
                    escape(out, text, true);
                    append(out, "</code>");
                }
                used = group(&m, 0).len();
            } else if used == 0
                && matches!(s[0], 32 | 92)
                && let Some(m) = cap(&r::BR, s)?
            {
                flush!();
                if !plain {
                    append(out, "<br>");
                }
                used = group(&m, 0).len();
            } else if used == 0
                && s[0] == 126
                && let Some(m) = cap(&r::DEL, s)?
            {
                flush!();
                self.container(out, plain, "del", group(&m, 2), depth)?;
                used = group(&m, 0).len();
            }
            if used == 0 {
                let auto = if s[0] == 60 {
                    cap(&r::AUTOLINK, s)?
                } else {
                    None
                };
                let angle = auto.is_some();
                if let Some(m) = if angle {
                    auto
                } else if !self.in_link {
                    cap(&r::URL, s)?
                } else {
                    None
                } {
                    flush!();
                    let email = m.get(2).is_some();
                    let mut label = group(&m, usize::from(angle));
                    if !angle && !email {
                        loop {
                            let prev = label;
                            label = cap(&r::BACKPEDAL, prev)?
                                .map(|m| group(&m, 0))
                                .unwrap_or_default();
                            if prev == label {
                                break;
                            }
                        }
                    }
                    used = if angle {
                        group(&m, 0).len()
                    } else {
                        label.len()
                    };
                    if plain {
                        out.extend(label);
                    } else {
                        let mut href = ascii(if email {
                            "mailto:"
                        } else if !angle && eq(group(&m, 1), "www.") {
                            "http://"
                        } else {
                            ""
                        });
                        href.extend(label);
                        let mut body = U::new();
                        escape(&mut body, label, false);
                        anchor(out, false, &href, &[], &body);
                    }
                } else {
                    let m = cap(&r::TEXT, s)?.ok_or(MarkdownError)?;
                    let text = group(&m, 0);
                    if pending.is_empty() {
                        literal = self.raw;
                    }
                    pending.extend(text);
                    used = text.len();
                    prev = if text.last() == Some(&95) {
                        last
                    } else {
                        text.last().copied()
                    };
                }
            }
            if used == 0 || used > s.len() {
                return Err(MarkdownError);
            }
            s = &s[used..];
        }
        self.flush(out, &mut pending, literal, plain);
        Ok(())
    }
    fn flush(&self, out: &mut U, pending: &mut U, literal: bool, plain: bool) {
        if plain || (literal && self.output == Output::StockHtml) {
            out.append(pending);
        } else {
            escape(out, pending, literal);
            pending.clear();
        }
    }
    fn container(
        &mut self,
        out: &mut U,
        plain: bool,
        tag: &str,
        text: &[u16],
        depth: usize,
    ) -> Result<()> {
        if plain {
            self.render(text, &mut U::new(), false, depth + 1)?;
            out.extend(text);
        } else {
            append(out, &format!("<{tag}>"));
            self.render(text, out, false, depth + 1)?;
            append(out, &format!("</{tag}>"));
        }
        Ok(())
    }
}
fn anchor(out: &mut U, image: bool, href: &[u16], title: &[u16], body: &[u16]) {
    let Some(href) = uri(href) else {
        if image {
            escape(out, body, false);
        } else {
            out.extend(body);
        }
        return;
    };
    append(out, if image { "<img src=\"" } else { "<a href=\"" });
    append(out, &href);
    out.push(34);
    if image {
        append(out, " alt=\"");
        out.extend(body);
        out.push(34);
    }
    if !title.is_empty() {
        append(out, " title=\"");
        escape(out, title, false);
        out.push(34);
    }
    out.push(62);
    if !image {
        out.extend(body);
        append(out, "</a>");
    }
}
struct Link<'a> {
    len: usize,
    label: &'a [u16],
    href: U,
    title: U,
}
fn unbracket(s: &[u16]) -> U {
    let mut out = U::new();
    let mut i = 0;
    while i < s.len() {
        if s[i] == 92 && matches!(s.get(i + 1), Some(91 | 93)) {
            i += 1;
        }
        out.push(s[i]);
        i += 1;
    }
    out
}
fn direct<'a>(m: &RegExpCaptures<'a>) -> Result<Option<Link<'a>>> {
    let raw = group(m, 0);
    let label = group(m, 1);
    let mut len = raw.len();
    let mut href = group(m, 2);
    let mut title = group(m, 3);
    if trim(href).starts_with(&[60]) {
        let url = trim(href);
        if !url.ends_with(&[62])
            || url[..url.len() - 1]
                .iter()
                .rev()
                .take_while(|&&u| u == 92)
                .count()
                % 2
                == 1
        {
            return Ok(None);
        }
    } else if href.contains(&41) {
        let mut nesting = 0;
        let mut escaped = false;
        for (i, &u) in href.iter().enumerate() {
            if escaped {
                escaped = false;
            } else if u == 92 {
                escaped = true;
            } else if u == 40 {
                nesting += 1;
            } else if u == 41 {
                if nesting == 0 {
                    href = &href[..i];
                    len = (4 + usize::from(raw[0] == 33) + label.len() + i).min(raw.len());
                    len = trim(&raw[..len]).len();
                    title = &[];
                    break;
                }
                nesting -= 1;
            }
        }
        if nesting > 0 {
            return Ok(None);
        }
    }
    href = trim(href);
    if href.starts_with(&[60]) {
        href = &href[1..href.len() - 1];
    }
    if title.len() >= 2 {
        title = &title[1..title.len() - 1];
    }
    Ok(Some(Link {
        len,
        label,
        href: unquote(href)?,
        title: unquote(title)?,
    }))
}
fn emphasis(s: &[u16], masked: &[u16], prev: Option<u16>) -> Result<Option<(usize, usize)>> {
    let Some(m) = cap(&r::EM_STRONG_L_DELIM, s)? else {
        return Ok(None);
    };
    if m.get(3).is_some()
        && let Some(u) = prev
        && cap(&LETTER_OR_NUMBER, &[u])?.is_some()
    {
        return Ok(None);
    }
    if (m.get(1).is_some() || m.get(2).is_some())
        && let Some(u) = prev
        && cap(&r::PUNCTUATION, &[u])?.is_none()
    {
        return Ok(None);
    }
    let left = s.iter().take_while(|&&u| u == s[0]).count();
    let mut total = left;
    let mut mid = 0;
    let re = if s[0] == 42 {
        &r::EM_STRONG_R_DELIM_AST
    } else {
        &r::EM_STRONG_R_DELIM_UND
    };
    let tail = &masked[masked.len().saturating_sub(s.len() - left)..];
    let mut at = 0;
    while let Some(m) = scan(re, tail, at)? {
        at = m.index() + group(&m, 0).len();
        let Some((n, delim)) = (1..=6).find_map(|n| m.get(n).map(|d| (n, d))) else {
            continue;
        };
        let right = delim.len();
        if matches!(n, 3 | 4) {
            total += right;
            continue;
        }
        if n >= 5 && left % 3 != 0 && (left + right).is_multiple_of(3) {
            mid += right;
            continue;
        }
        if total > right {
            total -= right;
            continue;
        }
        let right = right.min(total + mid);
        let lead = if matches!(group(&m, 0), [0xd800..=0xdbff, 0xdc00..=0xdfff, ..]) {
            2
        } else {
            1
        };
        let len = (left + m.index() + lead + right).min(s.len());
        let width = if left.min(right) % 2 == 1 { 1 } else { 2 };
        if len >= 2 * width {
            return Ok(Some((len, width)));
        }
        break;
    }
    Ok(None)
}
