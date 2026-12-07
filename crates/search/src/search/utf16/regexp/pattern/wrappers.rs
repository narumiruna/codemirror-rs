//! Remove a noncapturing group only when its entire body is another
//! noncapturing group. One pair of delimiters remains around the body, so
//! alternation, quantifier binding, scoped flags and capture numbers survive.

const OPEN: &[u16] = &[40, 63, 58]; // (?:

pub(super) fn compact(source: &[u16]) -> Option<Vec<u16>> {
    // Do not turn a source-length error into an executable short pattern.
    // Limit scratch as well as work, independently of the group depth.
    if source.len() > 1 << 20 || !source.windows(6).any(|w| w == [40, 63, 58, 40, 63, 58]) {
        return None;
    }
    let mut stack = Vec::new();
    let mut omit = vec![false; source.len()];
    let mut changed = false;
    let mut child = None;
    let mut class = false;
    let mut i = 0;
    while i < source.len() {
        match source[i] {
            92 => i += 1, // An escaped delimiter is not structural.
            91 => class = true,
            93 => class = false,
            40 if !class => stack.push(i),
            41 if !class && !stack.is_empty() => {
                let start = stack.pop().unwrap();
                if let Some((inner, end)) = child
                    && inner == start + OPEN.len()
                    && end + 1 == i
                    && source[start..].starts_with(OPEN)
                    && source[inner..].starts_with(OPEN)
                {
                    omit[start..inner].fill(true);
                    omit[i] = true;
                    changed = true;
                }
                child = Some((start, i));
            }
            _ => (),
        }
        i += 1;
    }
    changed.then(|| {
        source
            .iter()
            .zip(omit)
            .filter_map(|(&u, skip)| (!skip).then_some(u))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_remove_a_wrapper_around_one_complete_group() {
        for (source, expected) in [
            ("(?:(?:a|b))+(c)", Some("(?:a|b)+(c)")),
            ("(?:(?:(?:a)b))", Some("(?:(?:a)b)")),
            ("(?:(?:a)?)*", None),
            ("x(?:(?:a)|b)y", None),
            ("[(?:(?:))]", None),
            (r"\(?:\(?:a\)\)", None),
            (r"(?:(?:[\])]\)))", Some(r"(?:[\])]\))")),
            ("(?:(?:)))(?:(?:a))", Some("(?:))(?:a)")),
            ("((?:(?:a))", Some("((?:a)")),
        ] {
            let raw: Vec<_> = source.encode_utf16().collect();
            let reduced = compact(&raw).map(|s| String::from_utf16(&s).unwrap());
            assert_eq!(reduced.as_deref(), expected, "{source}");
        }
    }
}
