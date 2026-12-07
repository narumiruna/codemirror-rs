//! Object.prototype rules on immutable ordinary data. Select a method by
//! identity, not by the name of the configuration field that holds it.

use super::{
    ConfigMergeError as Error, ConfigObject, ConfigValue as V, Content, METHODS, Property,
    native_function, number, primitive,
};

// Accessor functions have stable identity even when reached through an
// inherited descriptor. Looking one up does not invoke it.
static PROTO_GET: std::sync::LazyLock<ConfigObject> =
    std::sync::LazyLock::new(|| native_function("get __proto__", 0));
static PROTO_SET: std::sync::LazyLock<ConfigObject> =
    std::sync::LazyLock::new(|| native_function("set __proto__", 1));

fn stock(f: &ConfigObject) -> Option<&'static str> {
    if f == &*PROTO_GET {
        return Some("get __proto__");
    }
    if f == &*PROTO_SET {
        return Some("set __proto__");
    }
    METHODS
        .iter()
        .find_map(|(&name, method)| (method == f).then_some(name))
}

pub(super) fn callable(f: &V) -> bool {
    matches!(f, V::Object(o) if o.0.native_call.is_some() || o.0.callable.is_some() || stock(o).is_some() || number::name(o).is_some() || primitive::native(o).is_some())
}

pub(super) fn call(
    f: Option<&V>,
    receiver: &ConfigObject,
    key: &[u16],
    args: &[&V],
) -> Result<V, Error> {
    let a = args.first().copied().unwrap_or(&V::Undefined);
    let b = args.get(1).copied().unwrap_or(&V::Undefined);
    let Some(V::Object(f)) = f else {
        return Err(Error::NotCallable(key.into()));
    };
    if let Some(callback) = &f.0.native_call {
        return callback(Some(receiver), args);
    }
    if let Some(callback) = &f.0.callable {
        return Ok(callback(receiver, a, b));
    }
    if let Some(name) = number::name(f) {
        return number::call(name, receiver, key, args);
    }
    if let Some(method) = primitive::native(f) {
        return primitive::call(method, receiver, key, args);
    }
    let name = stock(f).ok_or_else(|| Error::NotCallable(key.into()))?;
    let unsupported = || Error::UnsupportedMethod(key.into());
    Ok(match name {
        "constructor" => V::Object(a.boxed()),
        "valueOf" => V::Object(receiver.clone()),
        "get __proto__" => receiver.prototype().cloned().map_or(V::Null, V::Object),
        "set __proto__" => {
            if match a {
                V::Object(o) => receiver.prototype() != Some(o),
                V::Null => receiver.prototype().is_some(),
                _ => false,
            } {
                return Err(unsupported());
            }
            V::Undefined
        }
        "toString" => V::from(if receiver.number_value().is_some() {
            "[object Number]"
        } else if receiver.boolean_value().is_some() {
            "[object Boolean]"
        } else if receiver.string_value().is_some() {
            "[object String]"
        } else if matches!(receiver.0.slot, Some(super::Primitive::BigInt(_))) {
            "[object BigInt]"
        } else if matches!(receiver.0.slot, Some(super::Primitive::Symbol(_))) {
            "[object Symbol]"
        } else if receiver.0.regexp.is_some() {
            "[object RegExp]"
        } else if callable(&V::Object(receiver.clone())) {
            "[object Function]"
        } else {
            "[object Object]"
        }),
        "toLocaleString" => {
            let to_string = receiver.get("toString");
            if to_string == V::Object(f.clone()) {
                return Err(Error::RangeError(key.into()));
            } // recursive JS call
            call(Some(&to_string), receiver, key, &[])?
        }
        "isPrototypeOf" => V::Bool(
            matches!(a, V::Object(o) if std::iter::successors(o.prototype(), |p| p.prototype()).any(|p| p == receiver)),
        ),
        "hasOwnProperty" | "propertyIsEnumerable" | "__lookupGetter__" | "__lookupSetter__" => {
            if matches!(a, V::Symbol(_))
                || matches!(a, V::Object(o) if matches!(o.0.slot,Some(super::Primitive::Symbol(_))))
            {
                return Ok(
                    if matches!(name, "hasOwnProperty" | "propertyIsEnumerable") {
                        V::Bool(false)
                    } else {
                        V::Undefined
                    },
                );
            }
            let property = property_key(a, key)?;
            match name {
                "hasOwnProperty" => V::Bool(receiver.has_own_units(&property)),
                "propertyIsEnumerable" => V::Bool(
                    receiver
                        .latest()
                        .0
                        .fields
                        .get(&property)
                        .is_some_and(|f| f.enumerable),
                ),
                "__lookupGetter__"
                    if let Property::Field(field) = receiver.lookup(&property)
                        && let Content::Getter(f) = &field.content =>
                {
                    V::Object(f.clone())
                }
                _ if matches!(receiver.lookup(&property), Property::Prototype) => {
                    V::Object(if name == "__lookupGetter__" {
                        PROTO_GET.clone()
                    } else {
                        PROTO_SET.clone()
                    })
                }
                _ => V::Undefined,
            }
        }
        "__defineGetter__" | "__defineSetter__" if !callable(b) => {
            return Err(Error::NotCallable(key.into()));
        }
        _ => return Err(unsupported()), // mutation of the rules object
    })
}

/// Replacement calls have an undefined `this`, unlike merge calls. Do not
/// manufacture a boxed receiver for a user callback or a branded method.
fn unbound_builtin(f: &ConfigObject) -> bool {
    matches!(
        number::name(f),
        Some(
            "Number"
                | "isFinite"
                | "isInteger"
                | "isSafeInteger"
                | "isNaN"
                | "parseFloat"
                | "parseInt"
        )
    ) || matches!(
        primitive::native(f),
        Some((
            _,
            "Boolean" | "String" | "raw" | "fromCharCode" | "fromCodePoint"
        ))
    ) || stock(f) == Some("constructor")
}
pub(super) fn call_unbound(f: &V, key: &[u16], args: &[&V]) -> Result<V, Error> {
    let V::Object(o) = f else {
        return Err(Error::NotCallable(key.into()));
    };
    if let Some(callback) = &o.0.native_call {
        return callback(None, args);
    }
    if unbound_builtin(o) {
        return call(Some(f), &super::OBJECT_PROTOTYPE, key, args);
    }
    if stock(o) == Some("toString") {
        return Ok(V::from("[object Undefined]"));
    }
    if o.0.callable.is_some() {
        return Err(Error::UnsupportedMethod(key.into()));
    }
    Err(Error::TypeError(key.into()))
}

pub(super) fn property_key(v: &V, key: &[u16]) -> Result<Vec<u16>, Error> {
    let text = match v {
        V::String(s) => return Ok(s.clone()),
        V::Undefined => "undefined".into(),
        V::Symbol(_) => return Err(Error::TypeError(key.into())),
        V::BigInt(n) => n.to_string(),
        V::Object(o) if matches!(o.0.slot, Some(super::Primitive::Symbol(_))) => {
            return Err(Error::TypeError(key.into()));
        }
        V::Null => "null".into(),
        V::Bool(b) => b.to_string(),
        V::Number(n) => crate::js_number::spelling(*n),
        V::Object(o) => {
            if let Some(name) = number::name(o).or_else(|| primitive::native(o).map(|(_, n)| n)) {
                format!("function {name}() {{ [native code] }}")
            } else if let Some(name) = stock(o) {
                let name = if name == "constructor" {
                    "Object"
                } else {
                    name
                };
                format!("function {name}() {{ [native code] }}")
            } else {
                if o.0.callable.is_some() || o.0.native_call.is_some() {
                    return Err(Error::UnsupportedMethod(key.into()));
                }
                for name in ["toString", "valueOf"] {
                    let f = o.get(name);
                    if callable(&f) {
                        let result = call(Some(&f), o, key, &[])?;
                        if !matches!(result, V::Object(_)) {
                            return property_key(&result, key);
                        }
                    }
                }
                return Err(Error::TypeError(key.into()));
            }
        }
    };
    Ok(text.encode_utf16().collect())
}
