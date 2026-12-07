use super::{Error, V, method, radix_number, to_number};

pub(in super::super) fn space(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

pub(super) fn parse(name: &str, a: &V, radix: &V, key: &[u16]) -> Result<f64, Error> {
    let text = String::from_utf16_lossy(&method::property_key(a, key)?);
    let text = text.trim_start_matches(space);
    let (sign, text) = if let Some(s) = text.strip_prefix('-') {
        (-1., s)
    } else {
        (1., text.strip_prefix('+').unwrap_or(text))
    };
    if name == "parseFloat" {
        return Ok(sign * float(text));
    }
    // ToInt32 wraps even when the supplied radix is fractional or negative.
    let radix = (to_number(radix, key)?.trunc() % 4294967296.) as i64 as i32;
    let hex = text.starts_with("0x") || text.starts_with("0X");
    let (base, text) = match radix {
        0 | 16 if hex => (16, &text[2..]),
        0 => (10, text),
        2..=36 => (radix as u32, text),
        _ => return Ok(f64::NAN),
    };
    let len = text
        .bytes()
        .take_while(|&b| char::from(b).is_digit(base))
        .count();
    let digits = &text[..len];
    Ok(sign
        * if digits.is_empty() {
            f64::NAN
        } else if base == 10 {
            digits.parse().unwrap_or(f64::NAN)
        } else if base.is_power_of_two() {
            radix_number(digits.as_bytes(), base.trailing_zeros())
        } else {
            num_bigint::BigUint::parse_bytes(digits.as_bytes(), base)
                .unwrap()
                .to_string()
                .parse()
                .unwrap()
        })
}

fn float(text: &str) -> f64 {
    if text.starts_with("Infinity") {
        return f64::INFINITY;
    }
    let bytes = text.as_bytes();
    let digits = |i| bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
    let mut end = digits(0);
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        end += digits(end);
    }
    if matches!(&text[..end], "" | ".") {
        return f64::NAN;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let start = end + 1 + usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let count = digits(start);
        if count != 0 {
            end = start + count;
        }
    }
    text[..end].parse().unwrap_or(f64::NAN)
}
