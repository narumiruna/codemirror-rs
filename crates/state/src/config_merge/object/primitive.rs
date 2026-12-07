//! String indices are enumerable UTF-16 units, not iterator elements.

use super::{
    ConfigMergeError as Error, ConfigObject as Object, ConfigValue as V, Content, Data,
    OrdinaryConfigHost, Primitive, hidden, method, native_function, readonly,
};
use crate::config_merge::host::{fill_defaults, merge_input};
use std::sync::{Arc, LazyLock};

impl V {
    /// `Object(value)`: keep object identity or allocate a fresh wrapper.
    pub fn boxed(&self) -> Object {
        match self {
            V::Undefined | V::Null => Object::default(),
            V::Object(o) => o.clone(),
            V::BigInt(n) => Object::wrapper(Primitive::BigInt(n.clone()), &BIGINT.prototype),
            V::Symbol(s) => Object::wrapper(Primitive::Symbol(s.clone()), &SYMBOL.prototype),
            V::Number(n) => Object::boxed_number(*n),
            V::Bool(b) => Object::boxed_boolean(*b),
            V::String(s) => Object::boxed_string(s),
        }
    }

    /// Elements of a JavaScript String iterator. Keep pairs together and
    /// yield lone surrogates unchanged. Each element can itself be a config.
    pub fn string_elements(mut s: &[u16]) -> impl Iterator<Item = Self> + '_ {
        std::iter::from_fn(move || {
            let first = s.first()?;
            let width =
                if (0xd800..=0xdbff).contains(first) && matches!(s.get(1), Some(0xdc00..=0xdfff)) {
                    2
                } else {
                    1
                };
            let (element, rest) = s.split_at(width);
            s = rest;
            Some(V::String(element.into()))
        })
    }
}

/// Merge an iterable of ordinary objects or primitive values. Pull one
/// config at a time. `Object.keys(null)` and `Object.keys(undefined)` fail
/// before there is a field name (TypeError with an empty key). Nullish
/// defaults enumerate no keys. Null rules fail only at a conflict.
pub fn combine_config_values(
    configs: impl IntoIterator<Item = V>,
    defaults: &V,
    rules: &V,
) -> Result<Object, Error> {
    combine_config_try_values(configs.into_iter().map(Ok), defaults, rules)
}

/// Pull a native fallible iterator one item at a time. Return its first error
/// or the first merge error and drop the iterator before visiting defaults.
/// An iterator that owns a resource can perform cleanup in `Drop`.
pub fn combine_config_try_values<E: From<Error>>(
    configs: impl IntoIterator<Item = Result<V, E>>,
    defaults: &V,
    rules: &V,
) -> Result<Object, E> {
    let mut host = OrdinaryConfigHost;
    let mut result = Object::merge_result();
    let rules = (!matches!(rules, V::Null)).then(|| rules.boxed());
    for value in configs {
        let value = value?;
        if matches!(value, V::Undefined | V::Null) {
            return Err(Error::TypeError(Vec::new()).into());
        }
        merge_input(&mut host, &mut result, &value.boxed(), rules.as_ref())?;
    }
    if !matches!(defaults, V::Undefined | V::Null) {
        fill_defaults(&mut host, &mut result, &defaults.boxed())?;
    }
    Ok(result)
}

impl Object {
    fn wrapper(slot: Primitive, prototype: &Self) -> Self {
        Self(
            Arc::new(Data {
                slot: Some(slot),
                prototype: Some(prototype.clone()),
                ..Default::default()
            }),
            false,
        )
    }
    pub fn boxed_boolean(b: bool) -> Self {
        Self(
            Arc::new(Data {
                slot: Some(Primitive::Boolean(b)),
                prototype: Some(BOOLEAN.prototype.clone()),
                ..Data::default()
            }),
            false,
        )
    }
    pub fn boolean_value(&self) -> Option<bool> {
        match self.0.slot {
            Some(Primitive::Boolean(b)) => Some(b),
            _ => None,
        }
    }
    pub fn boxed_string(s: &[u16]) -> Self {
        let mut obj = Self(
            Arc::new(Data {
                slot: Some(Primitive::String(s.into())),
                prototype: Some(STRING.prototype.clone()),
                ..Data::default()
            }),
            false,
        );
        for (i, &unit) in s.iter().enumerate() {
            obj.define_property(
                &i.to_string().encode_utf16().collect::<Vec<_>>(),
                Content::Data(V::String(vec![unit])),
                true,
                false,
            );
        }
        readonly(&mut obj, "length", V::Number(s.len() as f64));
        obj
    }
    pub fn string_value(&self) -> Option<&[u16]> {
        match &self.0.slot {
            Some(Primitive::String(s)) => Some(s),
            _ => None,
        }
    }
}

// Non-enumerable string names matter to `get`, `hasOwnProperty`, and lookup
// after changing the result prototype, even for methods we cannot execute.
const STRING_METHODS: &[(&str, u8)] = &[
    ("anchor", 1),
    ("at", 1),
    ("big", 0),
    ("blink", 0),
    ("bold", 0),
    ("charAt", 1),
    ("charCodeAt", 1),
    ("codePointAt", 1),
    ("concat", 1),
    ("endsWith", 1),
    ("fontcolor", 1),
    ("fontsize", 1),
    ("fixed", 0),
    ("includes", 1),
    ("indexOf", 1),
    ("isWellFormed", 0),
    ("italics", 0),
    ("lastIndexOf", 1),
    ("link", 1),
    ("localeCompare", 1),
    ("match", 1),
    ("matchAll", 1),
    ("normalize", 0),
    ("padEnd", 1),
    ("padStart", 1),
    ("repeat", 1),
    ("replace", 2),
    ("replaceAll", 2),
    ("search", 1),
    ("slice", 2),
    ("small", 0),
    ("split", 2),
    ("strike", 0),
    ("sub", 0),
    ("substr", 2),
    ("substring", 2),
    ("sup", 0),
    ("startsWith", 1),
    ("toString", 0),
    ("toWellFormed", 0),
    ("trim", 0),
    ("trimStart", 0),
    ("trimLeft", 0),
    ("trimEnd", 0),
    ("trimRight", 0),
    ("toLocaleLowerCase", 0),
    ("toLocaleUpperCase", 0),
    ("toLowerCase", 0),
    ("toUpperCase", 0),
    ("valueOf", 0),
];

struct Intrinsics {
    prototype: Object,
    constructor: Object,
    functions: Vec<(&'static str, Object)>,
}
impl Intrinsics {
    fn new(
        name: &'static str,
        slot: Option<Primitive>,
        methods: &[(&'static str, u8)],
        statics: &[(&'static str, u8)],
    ) -> Self {
        let mut constructor = native_function(name, 1);
        let mut functions = Vec::new();
        for &(n, length) in statics {
            let f = native_function(n, length);
            hidden(&mut constructor, n, V::Object(f.clone()));
            functions.push((n, f));
        }
        functions.push((name, constructor.clone()));
        let mut prototype = Object::default();
        if let Some(Primitive::String(_)) = &slot {
            readonly(&mut prototype, "length", V::Number(0.));
        }
        Arc::make_mut(&mut prototype.0).slot = slot;
        hidden(
            &mut prototype,
            "constructor",
            V::Object(constructor.clone()),
        );
        for &(n, length) in methods {
            let f = match n {
                "trimLeft" => prototype.get("trimStart"),
                "trimRight" => prototype.get("trimEnd"),
                _ => {
                    let f = native_function(n, length);
                    functions.push((n, f.clone()));
                    V::Object(f)
                }
            };
            hidden(&mut prototype, n, f);
        }
        Self {
            prototype,
            constructor,
            functions,
        }
    }
}
static BOOLEAN: LazyLock<Intrinsics> = LazyLock::new(|| {
    Intrinsics::new(
        "Boolean",
        Some(Primitive::Boolean(false)),
        &[("toString", 0), ("valueOf", 0)],
        &[],
    )
});
static STRING: LazyLock<Intrinsics> = LazyLock::new(|| {
    Intrinsics::new(
        "String",
        Some(Primitive::String(Arc::default())),
        STRING_METHODS,
        &[("fromCharCode", 1), ("fromCodePoint", 1), ("raw", 1)],
    )
});

static BIGINT: LazyLock<Intrinsics> =
    LazyLock::new(|| Intrinsics::new("BigInt", None, &[("toString", 0), ("valueOf", 0)], &[]));
static SYMBOL: LazyLock<Intrinsics> =
    LazyLock::new(|| Intrinsics::new("Symbol", None, &[("toString", 0), ("valueOf", 0)], &[]));

pub(super) fn constructor_prototype(f: &Object) -> Option<&'static Object> {
    [&*BOOLEAN, &*STRING, &*BIGINT, &*SYMBOL]
        .into_iter()
        .find(|i| i.constructor == *f)
        .map(|i| &i.prototype)
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    BigInt,
    Symbol,
    String,
    Boolean,
}
pub(super) fn native(f: &Object) -> Option<(Kind, &'static str)> {
    [
        (Kind::Boolean, &*BOOLEAN),
        (Kind::String, &*STRING),
        (Kind::BigInt, &*BIGINT),
        (Kind::Symbol, &*SYMBOL),
    ]
    .into_iter()
    .find_map(|(kind, i)| {
        i.functions
            .iter()
            .find_map(|(n, obj)| (f == obj).then_some((kind, *n)))
    })
}

pub(super) fn call(
    (kind, name): (Kind, &str),
    receiver: &Object,
    key: &[u16],
    args: &[&V],
) -> Result<V, Error> {
    Ok(match (kind, name) {
        (_, "String") => V::String(match args.first() {
            Some(V::Symbol(s)) => s.spelling(),
            Some(v) => method::property_key(v, key)?,
            None => vec![],
        }),
        (_, "Boolean") => V::Bool(match args.first().copied().unwrap_or(&V::Undefined) {
            V::Undefined | V::Null => false,
            V::Bool(b) => *b,
            V::Number(n) => *n != 0. && !n.is_nan(),
            V::String(s) => !s.is_empty(),
            V::BigInt(n) => n.bits() != 0,
            V::Object(_) | V::Symbol(_) => true,
        }),
        (Kind::BigInt, "toString" | "valueOf") => {
            let Some(Primitive::BigInt(n)) = &receiver.0.slot else {
                return Err(Error::TypeError(key.into()));
            };
            if name == "valueOf" {
                V::BigInt(n.clone())
            } else {
                let radix = match args.first() {
                    None | Some(V::Undefined) => 10.,
                    Some(v) => super::number::to_number(v, key)?.trunc(),
                };
                if !(2. ..=36.).contains(&radix) {
                    return Err(Error::RangeError(key.into()));
                }
                V::from(n.to_str_radix(radix as u32).as_str())
            }
        }
        (Kind::Symbol, "toString" | "valueOf") => {
            let Some(Primitive::Symbol(s)) = &receiver.0.slot else {
                return Err(Error::TypeError(key.into()));
            };
            if name == "valueOf" {
                V::Symbol(s.clone())
            } else {
                V::String(s.spelling())
            }
        }
        (Kind::Boolean, "valueOf" | "toString") => {
            let b = receiver
                .boolean_value()
                .ok_or_else(|| Error::TypeError(key.into()))?;
            if name == "valueOf" {
                V::Bool(b)
            } else {
                V::from(if b { "true" } else { "false" })
            }
        }
        (Kind::String, "replace" | "replaceAll") => {
            return super::replacement::replace(receiver, args, key, name == "replaceAll");
        }
        (Kind::String, "slice" | "substring" | "substr") => {
            let s = method::property_key(&V::Object(receiver.clone()), key)?;
            let length = s.len() as f64;
            let arg = |i: usize, default: f64| -> Result<f64, Error> {
                match args.get(i) {
                    None | Some(V::Undefined) => Ok(default),
                    Some(v) => {
                        let n = super::number::to_number(v, key)?.trunc();
                        Ok(if n.is_nan() { 0. } else { n })
                    }
                }
            };
            let relative = |n: f64| {
                if n < 0. {
                    (length + n).max(0.)
                } else {
                    n.min(length)
                }
            };
            let a = arg(0, 0.)?;
            let b = arg(1, length)?;
            let (from, to) = match name {
                "substring" => {
                    let a = a.clamp(0., length);
                    let b = b.clamp(0., length);
                    (a.min(b), a.max(b))
                }
                "substr" => {
                    let a = relative(a);
                    (a, (a + b.max(0.)).min(length))
                }
                _ => {
                    let a = relative(a);
                    (a, relative(b).max(a))
                }
            };
            V::String(s[from as usize..to as usize].into())
        }
        (Kind::String, "valueOf" | "toString") => V::String(
            receiver
                .string_value()
                .ok_or_else(|| Error::TypeError(key.into()))?
                .into(),
        ),
        (Kind::String, name) => return super::string::call(name, receiver, args, key),
        _ => return Err(Error::UnsupportedMethod(key.into())),
    })
}
