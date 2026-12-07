use super::{Result, U, group, rules, scan};

pub(super) fn space(u: u16) -> bool {
    matches!(u,9..=13|32|160|0x1680|0x2000..=0x200a|0x2028|0x2029|0x202f|0x205f|0x3000|0xfeff)
}
pub(super) fn end(mut s: &[u16], test: impl Fn(u16) -> bool) -> &[u16] {
    while let [rest @ .., u] = s {
        if !test(*u) {
            break;
        }
        s = rest;
    }
    s
}
pub(super) fn trim(s: &[u16]) -> &[u16] {
    end(&s[s.iter().take_while(|&&u| space(u)).count()..], space)
}
pub(super) fn eq(s: &[u16], ascii: &str) -> bool {
    s.iter().copied().eq(ascii.bytes().map(u16::from))
}
pub(super) fn eq_i(s: &[u16], ascii: &str) -> bool {
    s.iter().all(|u| *u < 128)
        && s.iter()
            .map(|u| (*u as u8).to_ascii_lowercase())
            .eq(ascii.bytes())
}
pub(super) fn ascii(s: &str) -> U {
    s.encode_utf16().collect()
}
pub(super) fn append(out: &mut U, s: &str) {
    out.extend(s.encode_utf16());
}
pub(super) fn join_line(s: &mut U, line: &[u16]) {
    s.push(10);
    s.extend(line);
}
pub(super) fn unquote(s: &[u16]) -> Result<U> {
    if !s.contains(&92) {
        return Ok(s.to_vec());
    }
    let mut out = U::new();
    let mut pos = 0;
    while let Some(m) = scan(&rules::inline::ANY_PUNCTUATION, s, pos)? {
        out.extend(&s[pos..m.index()]);
        out.extend(group(&m, 1));
        pos = m.index() + group(&m, 0).len();
    }
    out.extend(&s[pos..]);
    Ok(out)
}
pub(super) fn key(s: &[u16]) -> U {
    // Lowercase well-formed runs together (including contextual final sigma).
    let mut out = U::new();
    let mut run = String::new();
    let mut ws = false;
    for c in char::decode_utf16(s.iter().copied()) {
        match c {
            Ok(c) if u16::try_from(u32::from(c)).is_ok_and(space) => {
                if !ws {
                    run.push(' ');
                }
                ws = true;
            }
            Ok(c) => {
                ws = false;
                run.push(c);
            }
            Err(e) => {
                out.extend(run.to_lowercase().encode_utf16());
                run.clear();
                out.push(e.unpaired_surrogate());
                ws = false;
            }
        }
    }
    out.extend(run.to_lowercase().encode_utf16());
    out
}
fn entity(s: &[u16]) -> bool {
    let (s, radix, limit) = match s {
        [35, 120 | 88, rest @ ..] => (rest, 16, 6),
        [35, rest @ ..] => (rest, 10, 7),
        _ => (s, 0, usize::MAX),
    };
    let n = s
        .iter()
        .take_while(|&&u| {
            u8::try_from(u).is_ok_and(|b| match radix {
                16 => b.is_ascii_hexdigit(),
                10 => b.is_ascii_digit(),
                _ => b.is_ascii_alphanumeric() || b == b'_',
            })
        })
        .count();
    n > 0 && n <= limit && s.get(n) == Some(&59)
}
pub(super) fn escape(out: &mut U, s: &[u16], all: bool) {
    for (i, &u) in s.iter().enumerate() {
        match u {
            38 if all || !entity(&s[i + 1..]) => append(out, "&amp;"),
            60 => append(out, "&lt;"),
            62 => append(out, "&gt;"),
            34 => append(out, "&quot;"),
            39 => append(out, "&#39;"),
            _ => out.push(u),
        }
    }
}
pub(super) fn uri(s: &[u16]) -> Option<String> {
    use std::fmt::Write;
    let mut out = String::new();
    for b in String::from_utf16(s).ok()?.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'();/?:@&=+$,#%".contains(&b) {
            out.push(b as char);
        } else {
            write!(out, "%{b:02X}").unwrap();
        }
    }
    Some(out)
}
