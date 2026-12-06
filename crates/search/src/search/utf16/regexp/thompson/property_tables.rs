//! Unicode 17.0 sets for single-code-point properties in the ordered matcher.

use std::borrow::Cow;

mod binary;
mod general_category;
mod scripts;

pub(super) enum CodePointSet {
    Binary(u64),
    Ranges(Cow<'static, [(u32, u32)]>),
}

impl CodePointSet {
    pub(super) fn contains(&self, point: u32) -> bool {
        match self {
            Self::Binary(bit) => {
                use binary::{MASK_BITS, MASKS, RUNS};
                // The first run starts at zero. All points in the run share
                // one mask, so the table needs just one lookup for any property.
                let next = RUNS.partition_point(|&run| run >> MASK_BITS <= point);
                let index = RUNS[next - 1] & ((1 << MASK_BITS) - 1);
                MASKS[index as usize] & bit != 0
            }
            Self::Ranges(ranges) => {
                let index = ranges.partition_point(|&(_, end)| end < point);
                ranges.get(index).is_some_and(|&(start, _)| start <= point)
            }
        }
    }
}

pub(super) fn lookup(name: &str) -> Option<CodePointSet> {
    if let Ok(index) = binary::ALIASES.binary_search_by_key(&name, |&(alias, _)| alias) {
        return Some(CodePointSet::Binary(1 << binary::ALIASES[index].1));
    }
    let ranges = script_ranges(name)
        .map(Cow::Borrowed)
        .or_else(|| general_category_ranges(name).map(Cow::Owned))?;
    Some(CodePointSet::Ranges(ranges))
}

fn script_ranges(name: &str) -> Option<&'static [(u32, u32)]> {
    use scripts::{ALIASES, RANGES, SLICES};
    let (property, value) = name.split_once('=')?;
    let kind = match property {
        "sc" | "Script" => 0,
        "scx" | "Script_Extensions" => 1,
        _ => return None,
    };
    let alias = ALIASES
        .binary_search_by_key(&value, |&(alias, _)| alias)
        .ok()?;
    let (from, to) = SLICES[usize::from(ALIASES[alias].1)][kind];
    Some(&RANGES[usize::from(from)..usize::from(to)])
}

fn general_category_ranges(name: &str) -> Option<Vec<(u32, u32)>> {
    use general_category::{ALIASES, RUNS};
    const CATEGORY_BITS: u32 = 5;
    const END: u32 = 0x110000 << CATEGORY_BITS;
    let value = name
        .strip_prefix("gc=")
        .or_else(|| name.strip_prefix("General_Category="))
        .unwrap_or(name);
    let index = ALIASES
        .binary_search_by_key(&value, |&(alias, _)| alias)
        .ok()?;
    let mask = ALIASES[index].1;
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for (&run, &next) in RUNS.iter().zip(RUNS[1..].iter().chain([&END])) {
        let category = run & ((1 << CATEGORY_BITS) - 1);
        if mask & (1 << category) == 0 {
            continue;
        }
        let (start, end) = (run >> CATEGORY_BITS, (next >> CATEGORY_BITS) - 1);
        if let Some((_, previous)) = ranges.last_mut()
            && *previous + 1 == start
        {
            *previous = end;
        } else {
            ranges.push((start, end));
        }
    }
    Some(ranges)
}
