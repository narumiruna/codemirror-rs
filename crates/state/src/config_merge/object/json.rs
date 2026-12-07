use super::{ConfigMergeError as Error, ConfigObject, ConfigValue as V, method, number};
use crate::utf16::write_json_string;

impl V {
    /// Serialize immutable configuration data in own-key order. Top-level
    /// undefined and functions produce `None`. An object's `toJSON` receives
    /// the property name. Number and String wrappers then undergo conversion;
    /// a Boolean wrapper supplies its internal Boolean value.
    pub fn to_json(&self) -> Result<Option<String>, Error> {
        let mut out = String::new();
        Ok(write(self, &[], &mut Vec::new(), &mut out)?.then_some(out))
    }
}
fn write(
    v: &V,
    key: &[u16],
    stack: &mut Vec<ConfigObject>,
    out: &mut String,
) -> Result<bool, Error> {
    let result;
    let mut v = v;
    if let V::Object(o) = v {
        let f = o.get("toJSON");
        if method::callable(&f) {
            result = method::call(Some(&f), o, key, &[&V::String(key.into())])?;
            v = &result;
        }
    }
    match v {
        V::Undefined | V::Symbol(_) => return Ok(false),
        V::BigInt(_) => return Err(Error::TypeError(key.into())),
        V::Object(o) if matches!(o.0.slot, Some(super::Primitive::BigInt(_))) => {
            return Err(Error::TypeError(key.into()));
        }
        V::Null => out.push_str("null"),
        V::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        V::Number(n) => out.push_str(&crate::js_number::json(*n)),
        V::String(s) => write_json_string(out, s.iter().copied()).unwrap(),
        V::Object(o) if o.number_value().is_some() => {
            out.push_str(&crate::js_number::json(number::to_number(v, key)?))
        }
        V::Object(o) if o.boolean_value().is_some() => {
            out.push_str(if o.boolean_value() == Some(true) {
                "true"
            } else {
                "false"
            })
        }
        V::Object(o) if o.string_value().is_some() => {
            write_json_string(out, method::property_key(v, key)?).unwrap()
        }
        V::Object(_) if method::callable(v) => return Ok(false),
        V::Object(o) => {
            if stack.contains(o) {
                return Err(Error::TypeError(key.into()));
            }
            stack.push(o.clone());
            out.push('{');
            let start = out.len();
            for (key, value) in o.entries() {
                let before = out.len();
                if before > start {
                    out.push(',');
                }
                write_json_string(out, key.iter().copied()).unwrap();
                out.push(':');
                if !write(&value, key, stack, out)? {
                    out.truncate(before);
                }
            }
            out.push('}');
            stack.pop();
        }
    }
    Ok(true)
}
