//! The internal Number slot is independent of the object's prototype chain.

use super::{
    ConfigMergeError as Error, ConfigObject, ConfigValue as V, Data, Primitive, hidden, method,
    native_function as function, readonly,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};

const INSTANCE: &[(&str, u8)] = &[
    ("toExponential", 1),
    ("toFixed", 1),
    ("toPrecision", 1),
    ("toString", 1),
    ("valueOf", 0),
    ("toLocaleString", 0),
];
const STATIC: &[(&str, u8)] = &[
    ("isFinite", 1),
    ("isInteger", 1),
    ("isNaN", 1),
    ("isSafeInteger", 1),
    ("parseFloat", 1),
    ("parseInt", 2),
];

static FUNCTIONS: LazyLock<BTreeMap<&'static str, ConfigObject>> = LazyLock::new(|| {
    let mut fs: BTreeMap<_, _> = INSTANCE
        .iter()
        .chain(STATIC)
        .map(|&(n, l)| (n, function(n, l)))
        .collect();
    let mut constructor = function("Number", 1);
    for &(n, _) in STATIC {
        hidden(&mut constructor, n, V::Object(fs[n].clone()));
    }
    for (k, n) in [
        ("MAX_VALUE", f64::MAX),
        ("MIN_VALUE", f64::from_bits(1)),
        ("NaN", f64::NAN),
        ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ("POSITIVE_INFINITY", f64::INFINITY),
        ("MAX_SAFE_INTEGER", 9007199254740991.),
        ("MIN_SAFE_INTEGER", -9007199254740991.),
        ("EPSILON", f64::EPSILON),
    ] {
        readonly(&mut constructor, k, V::Number(n));
    }
    fs.insert("Number", constructor);
    fs
});
pub(super) static PROTOTYPE: LazyLock<ConfigObject> = LazyLock::new(|| {
    let mut o = ConfigObject::default();
    Arc::make_mut(&mut o.0).slot = Some(Primitive::Number(0.));
    hidden(
        &mut o,
        "constructor",
        V::Object(FUNCTIONS["Number"].clone()),
    );
    for &(n, _) in INSTANCE {
        hidden(&mut o, n, V::Object(FUNCTIONS[n].clone()));
    }
    o
});
impl ConfigObject {
    /// Create a fresh `Object(number)` wrapper, including for NaN and negative zero.
    pub fn boxed_number(n: f64) -> Self {
        Self(
            Arc::new(Data {
                slot: Some(Primitive::Number(n)),
                prototype: Some(PROTOTYPE.clone()),
                ..Default::default()
            }),
            false,
        )
    }
    /// Like `Number.prototype.valueOf` on an object. An ordinary object that
    /// merely inherits from a Number wrapper does not have this internal slot.
    pub fn number_value(&self) -> Option<f64> {
        match self.0.slot {
            Some(Primitive::Number(n)) => Some(n),
            _ => None,
        }
    }
}
pub(super) fn name(f: &ConfigObject) -> Option<&'static str> {
    FUNCTIONS.iter().find_map(|(&n, v)| (v == f).then_some(n))
}
pub(super) fn is_constructor(f: &ConfigObject) -> bool {
    f == &FUNCTIONS["Number"]
}

mod parse;
pub(super) use parse::space;

pub(super) fn to_number(v: &V, key: &[u16]) -> Result<f64, Error> {
    convert_number(v, key, false)
}

fn convert_number(v: &V, key: &[u16], explicit: bool) -> Result<f64, Error> {
    Ok(match v {
        V::BigInt(n) if explicit => n.to_string().parse().unwrap(),
        V::Undefined => f64::NAN,
        V::BigInt(_) | V::Symbol(_) => return Err(Error::TypeError(key.into())),
        V::Null => 0.,
        V::Bool(b) => u8::from(*b).into(),
        V::Number(n) => *n,
        V::String(s) => {
            let s = String::from_utf16_lossy(s);
            let s = s.trim_matches(parse::space);
            match s {
                "" => 0.,
                "Infinity" | "+Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                _ if let [b'0', prefix, digits @ ..] = s.as_bytes()
                    && let Some(bits) = match prefix {
                        b'x' | b'X' => Some(4),
                        b'b' | b'B' => Some(1),
                        b'o' | b'O' => Some(3),
                        _ => None,
                    } =>
                {
                    radix_number(digits, bits)
                }
                _ if s
                    .bytes()
                    .any(|b| b.is_ascii_alphabetic() && !matches!(b, b'e' | b'E')) =>
                {
                    f64::NAN
                }
                _ => s.parse().unwrap_or(f64::NAN),
            }
        }
        V::Object(o) => {
            for n in ["valueOf", "toString"] {
                let f = o.get(n);
                if method::callable(&f) {
                    let primitive = method::call(Some(&f), o, key, &[])?;
                    if !matches!(primitive, V::Object(_)) {
                        return convert_number(&primitive, key, explicit);
                    }
                }
            }
            return Err(Error::TypeError(key.into()));
        }
    })
}
// Keep the leading 53 bits and round once, including ties to even. Do not
// round a large hexadecimal literal after each input digit.
fn radix_number(digits: &[u8], bits: u32) -> f64 {
    if digits.is_empty() {
        return f64::NAN;
    }
    let (mut mantissa, mut width, mut guard, mut sticky) = (0u64, 0usize, false, false);
    for &d in digits {
        let Some(d) = char::from(d).to_digit(1 << bits) else {
            return f64::NAN;
        };
        for i in (0..bits).rev() {
            let bit = d >> i & 1;
            if width == 0 && bit == 0 {
                continue;
            }
            width += 1;
            match width {
                1..=53 => mantissa = mantissa * 2 + u64::from(bit),
                54 => guard = bit != 0,
                _ => sticky |= bit != 0,
            }
        }
    }
    if width > 1024 {
        return f64::INFINITY;
    }
    if guard && (sticky || mantissa & 1 != 0) {
        mantissa += 1;
    }
    mantissa as f64 * 2f64.powi(width.saturating_sub(53) as i32)
}
// Rust formats exact ties to even. ECMAScript toFixed instead chooses the
// larger magnitude. For an exact half, the odd significand times 5^digits
// is unchanged modulo four, so we know whether the even choice rounded down.
fn rounded_down_at_half(n: f64, scale: i32) -> bool {
    let bits = n.abs().to_bits();
    let exp = (bits >> 52) as i32;
    let sig = (bits & ((1 << 52) - 1)) | if exp == 0 { 0 } else { 1 << 52 };
    if sig == 0 {
        return false;
    }
    let zeros = sig.trailing_zeros();
    let odd = sig >> zeros;
    exp.max(1) - 1023 - 52 + zeros as i32 + scale == -1
        && odd & 3 == 1
        && (scale >= 0
            || 5u64
                .checked_pow((-scale) as u32)
                .is_some_and(|divisor| odd.is_multiple_of(divisor)))
}
fn fixed(n: f64, digits: usize) -> String {
    let mut s = format!("{:.*}", digits, n.abs()).into_bytes();
    if rounded_down_at_half(n, digits as i32) {
        *s.last_mut().unwrap() += 1;
    }
    if n < 0. {
        s.insert(0, b'-');
    }
    String::from_utf8(s).unwrap()
}

// Rust supplies all significant digits, including trailing zeros, for the
// exact binary value. Adjust a midpoint before selecting the JS notation.
fn precision(n: f64, digits: usize, always_exponential: bool) -> String {
    let raw = format!("{:.*e}", digits - 1, n.abs());
    let (m, e) = raw.split_once('e').unwrap();
    let exp = e.parse::<i32>().unwrap();
    let mut sig = m.replace('.', "").into_bytes();
    if rounded_down_at_half(n, digits as i32 - 1 - exp) {
        *sig.last_mut().unwrap() += 1;
    }
    let sig = String::from_utf8(sig).unwrap();
    let point = exp + 1;
    let body = if always_exponential || exp < -6 || exp >= digits as i32 {
        let dot = if digits > 1 { "." } else { "" };
        format!("{}{dot}{}e{exp:+}", &sig[..1], &sig[1..])
    } else if point <= 0 {
        format!("0.{}{}", "0".repeat((-point) as usize), sig)
    } else if point == digits as i32 {
        sig
    } else {
        format!("{}.{}", &sig[..point as usize], &sig[point as usize..])
    };
    if n < 0. { format!("-{body}") } else { body }
}

// Generate fractional digits until their rounding interval contains the
// input double. Carry through the radix point when the upper digit wins.
fn radix_string(n: f64, radix: u32) -> String {
    let base = f64::from(radix);
    let value = n.abs();
    let mut integer = value.trunc();
    let mut fraction = value - integer;
    let mut delta = ((value.next_up() - value) * 0.5).max(f64::from_bits(1));
    let mut decimals = Vec::new();
    while fraction >= delta {
        fraction *= base;
        delta *= base;
        let digit = fraction as u32;
        decimals.push(digit);
        fraction -= f64::from(digit);
        if (fraction > 0.5 || fraction == 0.5 && !digit.is_multiple_of(2)) && fraction + delta > 1.
        {
            loop {
                match decimals.pop() {
                    Some(d) if d + 1 == radix => continue,
                    Some(d) => decimals.push(d + 1),
                    None => integer += 1.,
                }
                break;
            }
            break;
        }
    }
    let mut whole = Vec::new();
    while integer / base >= 2f64.powi(53) {
        whole.push(0);
        integer /= base;
    }
    loop {
        let digit = integer % base;
        whole.push(digit as u32);
        integer = (integer - digit) / base;
        if integer < 1. {
            break;
        }
    }
    let digit = |d| char::from_digit(d, radix).unwrap();
    let mut s = String::new();
    if n < 0. {
        s.push('-');
    }
    s.extend(whole.into_iter().rev().map(digit));
    if !decimals.is_empty() {
        s.push('.');
        s.extend(decimals.into_iter().map(digit));
    }
    s
}

pub(super) fn call(
    name: &str,
    receiver: &ConfigObject,
    key: &[u16],
    args: &[&V],
) -> Result<V, Error> {
    let arg = args.first().copied();
    if name == "Number" {
        return arg
            .map_or(Ok(0.), |v| convert_number(v, key, true))
            .map(V::Number);
    }
    let a = arg.unwrap_or(&V::Undefined);
    if let Some(result) = match name {
        "isFinite" => Some(matches!(a,V::Number(n) if n.is_finite())),
        "isInteger" => Some(matches!(a,V::Number(n) if n.fract()==0.)),
        "isNaN" => Some(matches!(a,V::Number(n) if n.is_nan())),
        "isSafeInteger" => {
            Some(matches!(a,V::Number(n) if n.fract()==0. && n.abs()<=9007199254740991.))
        }
        _ => None,
    } {
        return Ok(V::Bool(result));
    }
    if matches!(name, "parseInt" | "parseFloat") {
        return parse::parse(name, a, args.get(1).copied().unwrap_or(&V::Undefined), key)
            .map(V::Number);
    }
    if !INSTANCE.iter().any(|&(n, _)| n == name) {
        return Err(Error::UnsupportedMethod(key.into()));
    }
    let n = receiver
        .number_value()
        .ok_or_else(|| Error::TypeError(key.into()))?;
    match name {
        "valueOf" => Ok(V::Number(n)),
        "toLocaleString" => super::intl::format(n, args, key),
        "toPrecision" | "toExponential" => {
            if matches!(a, V::Undefined) {
                return Ok(V::from(
                    if name == "toPrecision" {
                        crate::js_number::spelling(n)
                    } else {
                        crate::js_number::scientific(n)
                    }
                    .as_str(),
                ));
            }
            let arg = to_number(a, key)?.trunc();
            let arg = if arg.is_nan() { 0. } else { arg };
            if !n.is_finite() {
                return Ok(V::from(crate::js_number::spelling(n).as_str()));
            }
            let exponential = name == "toExponential";
            if !(if exponential { 0. } else { 1. }..=100.).contains(&arg) {
                return Err(Error::RangeError(key.into()));
            }
            Ok(V::from(
                precision(n, arg as usize + usize::from(exponential), exponential).as_str(),
            ))
        }
        "toFixed" => {
            let d = to_number(a, key)?.trunc();
            let digits = if d.is_nan() { 0. } else { d };
            if !(0. ..=100.).contains(&digits) {
                return Err(Error::RangeError(key.into()));
            }
            if !n.is_finite() || n.abs() >= 1e21 {
                return Ok(V::from(crate::js_number::spelling(n).as_str()));
            }
            Ok(V::from(fixed(n, digits as usize).as_str()))
        }
        "toString" => {
            let radix = if matches!(a, V::Undefined) {
                10.
            } else {
                to_number(a, key)?.trunc()
            };
            if !(2. ..=36.).contains(&radix) {
                return Err(Error::RangeError(key.into()));
            }
            if radix == 10. || !n.is_finite() || n == 0. {
                return Ok(V::from(crate::js_number::spelling(n).as_str()));
            }
            Ok(V::from(radix_string(n, radix as u32).as_str()))
        }
        _ => Err(Error::UnsupportedMethod(key.into())),
    }
}
