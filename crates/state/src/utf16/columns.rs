//! Tab-expanded columns in UTF-16 units.

use std::num::NonZeroUsize;

use crate::Assoc;

use super::find_cluster_break;

/// Count text columns through a UTF-16 endpoint. Count a cluster once, even
/// if the endpoint stops inside it. A tab advances one unit to the next tab
/// stop. An endpoint past the end counts the whole string.
pub fn count_column(text: &[u16], tab_size: NonZeroUsize, to: usize) -> usize {
    columns(text, tab_size, false)
        .find_map(|(offset, column)| (offset >= to.min(text.len())).then_some(column))
        .expect("the iterator includes the text endpoint")
}

/// Return the first unit position at or after the requested column. When the
/// string is too short, return its length, or `None` in strict mode.
/// Unlike [`count_column`], a tab advances past its entire cluster.
pub fn find_column(
    text: &[u16],
    column: usize,
    tab_size: NonZeroUsize,
    strict: bool,
) -> Option<usize> {
    columns(text, tab_size, true)
        .find_map(|(offset, at)| (at >= column).then_some(offset))
        .or_else(|| (!strict).then_some(text.len()))
}

fn columns(
    text: &[u16],
    tab_size: NonZeroUsize,
    tabs_are_clusters: bool,
) -> impl Iterator<Item = (usize, usize)> {
    let size = tab_size.get();
    let mut column = 0usize;
    std::iter::once((0, 0)).chain(steps(text, tabs_are_clusters).map(move |(offset, tab)| {
        column = column.saturating_add(if tab { size - column % size } else { 1 });
        (offset, column)
    }))
}

pub(super) fn steps(text: &[u16], tabs_are_clusters: bool) -> impl Iterator<Item = (usize, bool)> {
    let mut offset = 0;
    std::iter::from_fn(move || {
        let tab = *text.get(offset)? == u16::from(b'\t');
        offset = if tab && !tabs_are_clusters {
            offset + 1
        } else {
            find_cluster_break(text, offset, Assoc::After, true).expect("valid unit offset")
        };
        Some((offset, tab))
    })
}
