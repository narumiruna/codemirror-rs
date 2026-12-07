//! Root collation for the default completion tie order. The caller can supply
//! a comparator for another locale.

use std::{borrow::Cow, cmp::Ordering, sync::LazyLock};

use icu_collator::{Collator, CollatorBorrowed};

static ROOT: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| {
    Collator::try_new(Default::default(), Default::default()).expect("compiled root collation")
});

pub(super) fn compare(a: &str, b: &str) -> Ordering {
    ROOT.compare(a, b)
}

pub(super) fn compare_units(a: &[u16], b: &[u16]) -> Ordering {
    ROOT.compare_utf16(&implicit_units(a), &implicit_units(b))
}

// ICU4X replaces lone surrogates with U+FFFD, whereas ICU4C assigns each
// one an implicit primary weight in code-point order. D800..E000 occupy a
// consecutive interval in that order. Represent that interval with a common
// private-use primary followed by an ordered private-use suffix. Escape E000
// itself, so a valid label cannot collide with an encoded surrogate.
fn implicit_units(units: &[u16]) -> Cow<'_, [u16]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < units.len() {
        let ch = units[i];
        if (0xd800..=0xdbff).contains(&ch)
            && units
                .get(i + 1)
                .is_some_and(|u| (0xdc00..=0xdfff).contains(u))
        {
            i += 2;
            continue;
        }
        if (0xd800..=0xe000).contains(&ch) {
            out.extend_from_slice(&units[start..i]);
            out.extend([0xe000, ch + 0x800]);
            start = i + 1;
        }
        i += 1;
    }
    if out.is_empty() {
        Cow::Borrowed(units)
    } else {
        out.extend_from_slice(&units[start..]);
        Cow::Owned(out)
    }
}
