//! Native ECMA-402 NumberFormat. Locale records ship with the Rust provider.
use super::{ConfigMergeError as Error, ConfigValue as V, method, number};
use formatjs_intl_numberformat::{GroupingInput, Options, registry::Registry};
use std::sync::LazyLock;

static LOCALES: LazyLock<Registry> = LazyLock::new(Registry::with_compiled_data);

fn string(v: &V, key: &[u16]) -> Result<String, Error> {
    Ok(String::from_utf16_lossy(&method::property_key(v, key)?))
}

fn locales(v: &V, key: &[u16]) -> Result<Vec<String>, Error> {
    let canonical = |tag: String| {
        formatjs_intl_getcanonicallocales::canonicalize_locale(&tag)
            .map_err(|_| Error::RangeError(key.into()))
    };
    match v {
        V::String(s) => Ok(vec![canonical(String::from_utf16_lossy(s))?]),
        V::Null => Err(Error::TypeError(key.into())),
        V::Object(o) => {
            let length = number::to_number(&o.get("length"), key)?.trunc();
            // Skip absent indices in the ordinary locale list without
            // iterating a sparse array-like object's entire numeric length.
            let mut indices = std::collections::BTreeSet::new();
            for p in std::iter::successors(Some(o), |o| o.prototype()) {
                for k in p.latest().0.fields.keys() {
                    let s = String::from_utf16_lossy(k);
                    if let Ok(i) = s.parse::<u64>()
                        && (i as f64) < length
                        && i < (1 << 53) - 1
                        && i.to_string() == s
                    {
                        indices.insert(i);
                    }
                }
            }
            indices
                .into_iter()
                .map(|i| match o.get(&i.to_string()) {
                    v @ (V::String(_) | V::Object(_)) => canonical(string(&v, key)?),
                    _ => Err(Error::TypeError(key.into())),
                })
                .collect()
        }
        _ => Ok(Vec::new()),
    }
}

pub(super) fn format(n: f64, args: &[&V], key: &[u16]) -> Result<V, Error> {
    let locales = locales(args.first().copied().unwrap_or(&V::Undefined), key)?;
    let error = |e| match e {
        formatjs_intl_numberformat::Error::Type(_) => Error::TypeError(key.into()),
        formatjs_intl_numberformat::Error::InvalidData(_)
        | formatjs_intl_numberformat::Error::MissingLocale => Error::UnsupportedMethod(key.into()),
        _ => Error::RangeError(key.into()),
    };
    if matches!(args.get(1), Some(V::Null)) {
        return Err(Error::TypeError(key.into()));
    }
    let mut options = Options::default();
    if let Some(V::Object(o)) = args.get(1) {
        let text = |name| match o.get(name) {
            V::Undefined => Ok(None),
            v => string(&v, key).map(Some),
        };
        let choice = |name, choices: &[&str]| -> Result<Option<String>, Error> {
            let value = text(name)?;
            if value.as_deref().is_some_and(|s| !choices.contains(&s)) {
                return Err(Error::RangeError(key.into()));
            }
            Ok(value)
        };
        let digit = |v: V| match v {
            V::Undefined => Ok(None),
            v => number::to_number(&v, key).map(Some),
        };
        options.locale_matcher = choice("localeMatcher", &["best fit", "lookup"])?;
        options.numbering_system = text("numberingSystem")?;
        if options.numbering_system.is_some() {
            LOCALES.create(&locales, &options).map_err(error)?;
        }
        options.style = choice("style", &["decimal", "percent", "currency", "unit"])?;
        options.currency = text("currency")?;
        if options
            .currency
            .as_ref()
            .is_some_and(|s| s.len() != 3 || !s.bytes().all(|b| b.is_ascii_alphabetic()))
        {
            return Err(Error::RangeError(key.into()));
        }
        if options.style.as_deref() == Some("currency") && options.currency.is_none() {
            return Err(Error::TypeError(key.into()));
        }
        options.currency_display = choice(
            "currencyDisplay",
            &["code", "symbol", "narrowSymbol", "name"],
        )?;
        options.currency_sign = choice("currencySign", &["standard", "accounting"])?;
        options.unit = text("unit")?;
        if options.unit.is_some() || options.style.as_deref() == Some("unit") {
            LOCALES.create(&locales, &options).map_err(error)?;
        }
        options.unit_display = choice("unitDisplay", &["short", "narrow", "long"])?;
        options.notation = choice(
            "notation",
            &["standard", "scientific", "engineering", "compact"],
        )?;
        let d = &mut options.digits;
        d.minimum_integer_digits = digit(o.get("minimumIntegerDigits"))?;
        if d.minimum_integer_digits
            .is_some_and(|n| !(1. ..=21.).contains(&n))
        {
            return Err(Error::RangeError(key.into()));
        }
        // Read these four properties now, but coerce only the digit families
        // selected by roundingPriority after the rounding options are read.
        let min_frac = o.get("minimumFractionDigits");
        let max_frac = o.get("maximumFractionDigits");
        let min_sig = o.get("minimumSignificantDigits");
        let max_sig = o.get("maximumSignificantDigits");
        d.rounding_increment = digit(o.get("roundingIncrement"))?;
        if d.rounding_increment.is_some_and(|n| {
            !(1. ..=5000.).contains(&n)
                || ![
                    1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000,
                ]
                .contains(&(n as i32))
        }) {
            return Err(Error::RangeError(key.into()));
        }
        d.rounding_mode = choice(
            "roundingMode",
            &[
                "ceil",
                "floor",
                "expand",
                "trunc",
                "halfCeil",
                "halfFloor",
                "halfExpand",
                "halfTrunc",
                "halfEven",
            ],
        )?;
        d.rounding_priority = choice(
            "roundingPriority",
            &["auto", "morePrecision", "lessPrecision"],
        )?;
        d.trailing_zero_display = choice("trailingZeroDisplay", &["auto", "stripIfInteger"])?;
        let both = !matches!(d.rounding_priority.as_deref(), None | Some("auto"));
        let significant = !matches!(min_sig, V::Undefined) || !matches!(max_sig, V::Undefined);
        if both || significant {
            d.minimum_significant_digits = digit(min_sig)?;
            d.maximum_significant_digits = digit(max_sig)?;
        }
        if both || !significant {
            d.minimum_fraction_digits = digit(min_frac)?;
            d.maximum_fraction_digits = digit(max_frac)?;
        }
        // Stop on an invalid digit combination before reading compactDisplay.
        LOCALES.create(&locales, &options).map_err(error)?;
        options.compact_display = choice("compactDisplay", &["short", "long"])?;
        options.use_grouping = match o.get("useGrouping") {
            V::Undefined => None,
            V::Bool(b) => Some(GroupingInput::Boolean(b)),
            V::Null => Some(GroupingInput::Boolean(false)),
            V::Number(n) if n == 0. || n.is_nan() => Some(GroupingInput::Boolean(false)),
            V::BigInt(n) if n.bits() == 0 => Some(GroupingInput::Boolean(false)),
            V::String(s) if s.is_empty() => Some(GroupingInput::Boolean(false)),
            v => {
                let s = string(&v, key)?;
                if !["min2", "always", "auto", "true", "false"].contains(&s.as_str()) {
                    return Err(Error::RangeError(key.into()));
                }
                Some(GroupingInput::Name(s))
            }
        };
        options.sign_display = text("signDisplay")?;
    }
    let value = if n == 0. && n.is_sign_negative() {
        "-0".into()
    } else {
        crate::js_number::spelling(n)
    };
    LOCALES
        .create(&locales, &options)
        .and_then(|fmt| fmt.format(&value))
        .map(|s| V::from(s.as_str()))
        .map_err(error)
}
