//! Scalar String methods. Preserve lone surrogates even across Unicode transforms.
use super::{ConfigMergeError as Error, ConfigObject as Object, ConfigValue as V, method, number};
use unicode_normalization::UnicodeNormalization;

pub(super) fn call(name: &str, receiver: &Object, args: &[&V], key: &[u16]) -> Result<V, Error> {
    let arg = |i| args.get(i).copied().unwrap_or(&V::Undefined);
    let integer = |i, default| -> Result<f64, Error> {
        if matches!(arg(i), V::Undefined) {
            return Ok(default);
        }
        let n = number::to_number(arg(i), key)?.trunc();
        Ok(if n.is_nan() { 0. } else { n })
    };
    if matches!(name, "fromCharCode" | "fromCodePoint") {
        let mut s = vec![];
        for v in args {
            let n = number::to_number(v, key)?;
            if name == "fromCharCode" {
                s.push((n.trunc() % 65536.) as i64 as u16)
            } else if !(0. ..=1114111.).contains(&n) || n.fract() != 0. {
                return Err(Error::RangeError(key.into()));
            } else if n <= 65535. {
                s.push(n as u16)
            } else {
                let p = n as u32 - 0x10000;
                s.extend([0xd800 + (p >> 10) as u16, 0xdc00 + (p & 1023) as u16]);
            }
        }
        return Ok(V::String(s));
    }
    let mut s = method::property_key(&V::Object(receiver.clone()), key)?;
    let len = s.len() as f64;
    Ok(match name {
        "at" | "charAt" | "charCodeAt" | "codePointAt" => {
            let mut n = integer(0, 0.)?;
            if name == "at" && n < 0. {
                n += len;
            }
            if n < 0. || n >= len {
                match name {
                    "charAt" => V::String(vec![]),
                    "charCodeAt" => V::Number(f64::NAN),
                    _ => V::Undefined,
                }
            } else {
                let i = n as usize;
                match name {
                    "charCodeAt" => V::Number(s[i].into()),
                    "codePointAt" => V::Number(crate::utf16::numeric::code_point_at(&s, n)),
                    _ => V::String(vec![s[i]]),
                }
            }
        }
        "concat" => {
            for v in args {
                s.extend(method::property_key(v, key)?);
            }
            V::String(s)
        }
        "startsWith" | "endsWith" | "includes" | "indexOf" | "lastIndexOf" => {
            if matches!(name, "startsWith" | "endsWith" | "includes")
                && matches!(arg(0),V::Object(o) if o.0.regexp.is_some())
            {
                return Err(Error::TypeError(key.into()));
            }
            let search = method::property_key(arg(0), key)?;
            let pos = if name == "lastIndexOf" {
                let n = number::to_number(arg(1), key)?;
                if n.is_nan() { len } else { n.trunc() }
            } else {
                integer(1, if name == "endsWith" { len } else { 0. })?
            };
            let pos = pos.clamp(0., len) as usize;
            match name {
                "startsWith" => V::Bool(s[pos..].starts_with(&search)),
                "endsWith" => V::Bool(s[..pos].ends_with(&search)),
                _ => {
                    let index = if search.is_empty() {
                        Some(pos)
                    } else if name == "lastIndexOf" {
                        s[..s.len().min(pos.saturating_add(search.len()))]
                            .windows(search.len())
                            .rposition(|w| w == search)
                    } else {
                        s[pos..]
                            .windows(search.len())
                            .position(|w| w == search)
                            .map(|i| i + pos)
                    };
                    if name == "includes" {
                        V::Bool(index.is_some())
                    } else {
                        V::Number(index.map_or(-1., |n| n as f64))
                    }
                }
            }
        }
        "trim" | "trimStart" | "trimEnd" => {
            let ws = |c: &u16| char::from_u32((*c).into()).is_some_and(number::space);
            let start = if name == "trimEnd" {
                0
            } else {
                s.iter().take_while(|c| ws(c)).count()
            };
            let end = if name == "trimStart" {
                s.len()
            } else {
                s.len() - s[start..].iter().rev().take_while(|c| ws(c)).count()
            };
            V::String(s[start..end].into())
        }
        "isWellFormed" => V::Bool(char::decode_utf16(s).all(|r| r.is_ok())),
        "toWellFormed" => V::from(String::from_utf16_lossy(&s).as_str()),
        "normalize" | "toLowerCase" | "toUpperCase" => {
            let form = if name != "normalize" || matches!(arg(0), V::Undefined) {
                "NFC".into()
            } else {
                String::from_utf16_lossy(&method::property_key(arg(0), key)?)
            };
            if !matches!(form.as_str(), "NFC" | "NFD" | "NFKC" | "NFKD") {
                return Err(Error::RangeError(key.into()));
            }
            let transform = |t: &str| -> String {
                match name {
                    "toLowerCase" => t.to_lowercase(),
                    "toUpperCase" => t.to_uppercase(),
                    _ => match form.as_str() {
                        "NFD" => t.nfd().collect(),
                        "NFKC" => t.nfkc().collect(),
                        "NFKD" => t.nfkd().collect(),
                        _ => t.nfc().collect(),
                    },
                }
            };
            let mut run = String::new();
            let mut out = vec![];
            for c in char::decode_utf16(s) {
                match c {
                    Ok(c) => run.push(c),
                    Err(e) => {
                        out.extend(transform(&run).encode_utf16());
                        run.clear();
                        out.push(e.unpaired_surrogate());
                    }
                }
            }
            out.extend(transform(&run).encode_utf16());
            V::String(out)
        }
        "repeat" => {
            let count = integer(0, 0.)?;
            if count < 0. || count.is_infinite() || count * len > MAX_UNITS {
                return Err(Error::RangeError(key.into()));
            }
            if !s.is_empty() {
                s = s.repeat(count as usize);
            }
            V::String(s)
        }
        "padStart" | "padEnd" => {
            let target = integer(0, 0.)?;
            if target > len {
                let fill = if matches!(arg(1), V::Undefined) {
                    vec![32]
                } else {
                    method::property_key(arg(1), key)?
                };
                if !fill.is_empty() {
                    if target > MAX_UNITS {
                        return Err(Error::RangeError(key.into()));
                    }
                    let pad = fill.iter().copied().cycle().take(target as usize - s.len());
                    if name == "padStart" {
                        s = pad.chain(s).collect()
                    } else {
                        s.extend(pad)
                    }
                }
            }
            V::String(s)
        }
        "anchor" | "big" | "blink" | "bold" | "fixed" | "fontcolor" | "fontsize" | "italics"
        | "link" | "small" | "strike" | "sub" | "sup" => {
            let (tag, attr) = match name {
                "anchor" => ("a", "name"),
                "bold" => ("b", ""),
                "fixed" => ("tt", ""),
                "fontcolor" => ("font", "color"),
                "fontsize" => ("font", "size"),
                "italics" => ("i", ""),
                "link" => ("a", "href"),
                _ => (name, ""),
            };
            let mut out: Vec<_> = format!("<{tag}").encode_utf16().collect();
            if !attr.is_empty() {
                out.extend(format!(" {attr}=\"").encode_utf16());
                for c in method::property_key(arg(0), key)? {
                    if c == 34 {
                        out.extend("&quot;".encode_utf16())
                    } else {
                        out.push(c)
                    }
                }
                out.push(34);
            }
            out.push(62);
            out.extend(s);
            out.extend(format!("</{tag}>").encode_utf16());
            V::String(out)
        }
        _ => return Err(Error::UnsupportedMethod(key.into())),
    })
}
// V8's 64-bit maximum String length. Reject impossible padding before allocating.
const MAX_UNITS: f64 = 0x1fff_ffe8_u32 as f64;
