//! Unicode simple folding shared by exact-unit regular expression adapters.

// Inclusive code-point runs with a stride and signed folding delta.
const FOLDS: &[(u32, u32, u32, i32)] = include!("unicode_case_fold/ranges.rs");

/// Canonicalize a code point with Unicode simple folding. Isolated UTF-16
/// surrogate units have no mapping and remain unchanged.
pub fn fold(code: u32) -> u32 {
    if let Ok(ascii) = u8::try_from(code)
        && ascii.is_ascii()
    {
        return ascii.to_ascii_lowercase().into();
    }
    let index = FOLDS.partition_point(|&(_, end, _, _)| end < code);
    if let Some(&(start, _, stride, delta)) = FOLDS.get(index)
        && code >= start
        && (code - start).is_multiple_of(stride)
    {
        return code.wrapping_add_signed(delta);
    }
    code
}

/// All nonidentity mappings in code-point order.
pub fn mappings() -> impl Iterator<Item = (u32, u32)> {
    FOLDS.iter().flat_map(|&(start, end, stride, delta)| {
        (start..=end)
            .step_by(stride as usize)
            .map(move |source| (source, source.wrapping_add_signed(delta)))
    })
}

/// Iterate over the canonical code point and every source that folds to it.
pub fn equivalents(code: u32) -> impl Iterator<Item = u32> {
    let canonical = fold(code);
    std::iter::once(canonical).chain(FOLDS.iter().filter_map(
        move |&(start, end, stride, delta)| {
            let source = canonical.wrapping_sub_signed(delta);
            (source >= start && source <= end && (source - start).is_multiple_of(stride))
                .then_some(source)
        },
    ))
}
