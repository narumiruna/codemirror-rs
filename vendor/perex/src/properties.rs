//! Shared immutable Unicode membership data; programs store only property IDs.
#[path = "property_data.rs"]
mod data;

// The stream parser always uses the bundled Unicode database.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Membership {}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Query;

impl Membership {
    pub(crate) fn query(self) -> Query {
        Query
    }
    pub(crate) fn contains(self, id: u32, c: u32) -> bool {
        contains_data(id, c)
    }
}

impl Query {
    pub(crate) fn contains(self, id: u32, c: u32) -> bool {
        contains_data(id, c)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Resolver {}

impl Resolver {
    pub(crate) fn require(&mut self) -> Membership {
        Membership {}
    }
    pub(crate) fn get(self) -> Membership {
        Membership {}
    }
}

pub(crate) fn identifier(resolver: &mut Resolver, c: u32, first: bool) -> bool {
    if c < 128 {
        return matches!(c, 36 | 65..=90 | 95 | 97..=122) || (!first && matches!(c, 48..=57));
    }
    (!first && matches!(c, 0x200c | 0x200d))
        || resolver.require().contains(
            if first {
                data::ID_START
            } else {
                data::ID_CONTINUE
            },
            c,
        )
}

pub(crate) fn valid(id: u32) -> bool {
    (id as usize) < data::PROPERTIES.len()
}

/// Exact ASCII membership already stored in the shared descriptor table.
pub(crate) fn ascii(id: u32) -> u128 {
    let row = data::PROPERTIES[id as usize];
    u128::from(row[2])
        | (u128::from(row[3]) << 32)
        | (u128::from(row[4]) << 64)
        | (u128::from(row[5]) << 96)
}

// The VM keeps an ordinary function entry. Only the statically selected DFA
// expands the query into its character-class builder.
fn contains_data(id: u32, c: u32) -> bool {
    contains_inline(id, c)
}

/// ASCII stays in the small descriptor table; non-ASCII membership uses a
/// category mask or binary search over shared, disjoint interval boundaries.
#[inline(always)]
fn contains_inline(id: u32, c: u32) -> bool {
    let row = data::PROPERTIES[id as usize];
    if c < 128 {
        return row[2 + c as usize / 32] & (1 << (c % 32)) != 0;
    }
    if row[0] & 0x80000000 != 0 {
        let at = data::CATEGORY.partition_point(|&value| value >> 5 <= c);
        row[1] & (1 << (data::CATEGORY[at - 1] & 31)) != 0
    } else {
        let boundaries = &data::BOUNDS[row[0] as usize..(row[0] + row[1]) as usize];
        boundaries.partition_point(|&point| point <= c) % 2 != 0
    }
}

// First possible membership change after a non-ASCII point. Used when
// deciding if a Unicode class needs a standalone surrogate-aware matcher.
pub(crate) fn next_boundary(id: u32, cp: u32) -> u32 {
    let row = data::PROPERTIES[id as usize];
    if row[0] & 0x80000000 != 0 {
        let i = data::CATEGORY.partition_point(|&v| v >> 5 <= cp);
        data::CATEGORY.get(i).map_or(0x110000, |v| v >> 5)
    } else {
        let bounds = &data::BOUNDS[row[0] as usize..(row[0] + row[1]) as usize];
        bounds
            .get(bounds.partition_point(|&v| v <= cp))
            .copied()
            .unwrap_or(0x110000)
    }
}

fn lookup(table: &[[u32; 2]], name: &[u8]) -> Option<u32> {
    table
        .binary_search_by(|row| {
            let start = (row[0] & 0xffffff) as usize;
            let length = (row[0] >> 24) as usize;
            data::NAMES[start..start + length].cmp(name)
        })
        .ok()
        .map(|at| table[at][1])
}

pub(crate) fn resolve(name: &[u8], value: Option<&[u8]>) -> Option<u32> {
    let Some(value) = value else {
        return lookup(data::LONE, name);
    };
    match name {
        b"gc" | b"General_Category" => lookup(data::GENERAL_CATEGORY, value),
        b"sc" | b"Script" => lookup(data::SCRIPT, value),
        b"scx" | b"Script_Extensions" => {
            lookup(data::SCRIPT, value).map(|id| id + data::EXTENSION_OFFSET)
        }
        _ => None,
    }
}
