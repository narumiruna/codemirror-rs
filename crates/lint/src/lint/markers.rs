use std::{ops::Range, sync::Arc};

use crate::{
    EditorState, Range as StoredRange, RangeSet, RangeSetBuilder, RangeValue, Text,
    view::{
        MarkDecoration,
        decorations::{Decoration, DecorationSet, WidgetSpec},
    },
};

use super::{Diagnostic, LintState, LocatedDiagnostic, Severity};

/// One native diagnostic marker. A point stays before insertions at its position.
#[derive(Clone, Debug)]
pub struct DiagnosticMarker {
    diagnostics: Arc<[Arc<Diagnostic>]>,
    point: bool,
    inclusive_end: bool,
}

impl DiagnosticMarker {
    pub fn diagnostics(&self) -> &[Arc<Diagnostic>] {
        &self.diagnostics
    }

    pub fn severity(&self) -> Severity {
        self.diagnostics
            .iter()
            .map(|d| d.severity)
            .max()
            .unwrap_or(Severity::Hint)
    }

    fn decoration(&self) -> Decoration<&'static str> {
        let (mark, point) = match self.severity() {
            Severity::Hint => (
                "cm-lintRange cm-lintRange-hint",
                "cm-lintPoint cm-lintPoint-hint",
            ),
            Severity::Info => (
                "cm-lintRange cm-lintRange-info",
                "cm-lintPoint cm-lintPoint-info",
            ),
            Severity::Warning => (
                "cm-lintRange cm-lintRange-warning",
                "cm-lintPoint cm-lintPoint-warning",
            ),
            Severity::Error => (
                "cm-lintRange cm-lintRange-error",
                "cm-lintPoint cm-lintPoint-error",
            ),
        };
        if self.point {
            return Decoration::widget(point, WidgetSpec::default());
        }
        let mut class = mark.to_owned();
        for extra in self
            .diagnostics
            .iter()
            .filter_map(|d| d.mark_class.as_deref())
        {
            if !extra.is_empty() {
                class.push(' ');
                class.push_str(extra);
            }
        }
        Decoration::mark(MarkDecoration::new(class).with_inclusive_edges(false, self.inclusive_end))
    }
}

/// Project the current body diagnostic marks and inline point widgets.
///
/// Each segment uses its highest severity. A diagnostic that covers only one
/// to nine stored line breaks can become a point widget. Embedded CR and LF
/// in a stored line are content. In raw text, an explicit CR separator treats
/// only CR as a break, even in CRLF. An explicit CRLF separator treats lone
/// LF as content.
/// A mark adds custom classes in the segment's diagnostic order. Its end is
/// inclusive at a split where a diagnostic continues. A point widget uses
/// only stock classes and stays before insertions.
/// Edits map the stored decoration layers and keep the identity of each
/// surviving decoration. A diagnostic publication replaces the decorations.
/// There are no decorations when lint is disabled or has no markers. Use
/// [`super::lint_panel_active_mark`] separately for the selected row's mark.
pub fn lint_diagnostic_decorations(state: &EditorState) -> DecorationSet<&'static str> {
    LintState::get(state).map_or_else(DecorationSet::empty, |lint| {
        lint.decorations.as_ref().clone()
    })
}

pub(super) fn decoration_set(
    text: &Text,
    markers: &RangeSet<DiagnosticMarker>,
) -> DecorationSet<&'static str> {
    let ranges = markers
        .iter(0)
        .map(|marker| StoredRange::new(marker.from, marker.to, marker.value.decoration()))
        .collect();
    DecorationSet::new(text, ranges, false).expect("valid diagnostic decorations")
}

impl RangeValue for DiagnosticMarker {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.diagnostics, &other.diagnostics)
            && self.point == other.point
            && self.inclusive_end == other.inclusive_end
    }

    fn start_side(&self) -> i32 {
        if self.point { -2 } else { 2 }
    }

    fn end_side(&self) -> i32 {
        if self.point {
            -2
        } else if self.inclusive_end {
            1
        } else {
            -3
        }
    }

    fn is_point(&self) -> bool {
        self.point
    }
}

/// Split overlapping diagnostics at every start and end. Insertions inside
/// a diagnostic at a split belong to the preceding segment.
pub(super) fn build<'a>(
    text: &Text,
    line_separator: Option<&str>,
    diagnostics: impl Iterator<Item = &'a Arc<Diagnostic>>,
) -> RangeSet<DiagnosticMarker> {
    let mut sorted: Vec<_> = diagnostics.collect();
    sorted.sort_by_key(|d| (d.range.start, d.range.end));
    let mut pending = sorted.into_iter().peekable();
    let mut active: Vec<Arc<Diagnostic>> = Vec::new();
    let mut markers = RangeSetBuilder::new();
    let mut pos = 0;
    while !active.is_empty() || pending.peek().is_some() {
        let from = if active.is_empty() {
            pending.peek().expect("a pending diagnostic").range.start
        } else {
            pos
        };
        while pending.peek().is_some_and(|d| d.range.start == from) {
            active.push(pending.next().expect("a pending diagnostic").clone());
        }
        let to = active
            .iter()
            .map(|d| d.range.end)
            .chain(pending.peek().map(|d| d.range.start))
            .min()
            .expect("an active diagnostic");
        let point = from == to
            || active.iter().any(|d| d.range == (from..to))
                && short_line_breaks(text, from..to, line_separator);
        markers
            .add(
                from,
                if point { from } else { to },
                DiagnosticMarker {
                    inclusive_end: active.iter().any(|d| d.range.end > to),
                    diagnostics: active.as_slice().into(),
                    point,
                },
            )
            .expect("ordered diagnostic marker");
        pos = to;
        if pos == text.len() {
            break;
        }
        active.retain(|d| d.range.end > pos);
    }
    markers.finish()
}

fn short_line_breaks(text: &Text, range: Range<usize>, line_separator: Option<&str>) -> bool {
    const LIMIT: usize = 10;
    if text.has_explicit_lines() {
        // Each stored break occupies at most two bytes. Bound the cursor's
        // range before it can borrow a long chunk of content across leaves.
        if range.len() > 2 * (LIMIT - 1) {
            return false;
        }
        let mut cursor = text
            .cursor_range(range.start, range.end)
            .expect("valid diagnostic range");
        let mut breaks = 0;
        while cursor.next().is_some() {
            breaks += 1;
            if !cursor.line_break() || breaks == LIMIT {
                return false;
            }
        }
        return true;
    }

    let bytes = text.as_str().as_bytes();
    if line_separator == Some("\r") {
        return range.len() < LIMIT && bytes[range].iter().all(|&byte| byte == b'\r');
    }
    let mut breaks = 0;
    for at in range.clone() {
        match bytes[at] {
            b'\n' if line_separator != Some("\r\n") || at > 0 && bytes[at - 1] == b'\r' => {
                breaks += 1;
            }
            b'\r' if line_separator != Some("\n") && bytes.get(at + 1) == Some(&b'\n') => {
                breaks += usize::from(at + 1 == range.end);
            }
            _ => return false,
        }
        if breaks >= LIMIT {
            return false;
        }
    }
    true
}

// The pin reads the last matching marker's end in layer order, even for a
// tooltip action. This is not necessarily the end of the full mapped range.
pub(super) fn find_selection(
    markers: &RangeSet<DiagnosticMarker>,
    wanted: Option<&Arc<Diagnostic>>,
    after: usize,
) -> Option<LocatedDiagnostic> {
    let mut found: Option<LocatedDiagnostic> = None;
    markers.between(after, usize::MAX, |marker| {
        let diagnostics = marker.value.diagnostics();
        if wanted.is_some_and(|diagnostic| !contains(diagnostics, diagnostic)) {
            return true;
        }
        if let Some(found) = &mut found {
            if !contains(diagnostics, &found.diagnostic) {
                return false;
            }
            // A point in a later layer can set the head before the anchor.
            found.range.end = marker.to;
        } else {
            found = Some(LocatedDiagnostic {
                range: marker.from..marker.to,
                diagnostic: wanted.unwrap_or(&diagnostics[0]).clone(),
            });
        }
        true
    });
    found
}

pub(super) fn find_panel_selection(
    markers: &RangeSet<DiagnosticMarker>,
    wanted: Option<&Arc<Diagnostic>>,
    after: usize,
) -> Option<LocatedDiagnostic> {
    let mut found = find_selection(markers, wanted, after)?;
    // Collapse reversed bounds to avoid an invalid active mark.
    found.range.end = found.range.end.max(found.range.start);
    Some(found)
}

pub(super) fn full_range(
    markers: &RangeSet<DiagnosticMarker>,
    diagnostic: &Arc<Diagnostic>,
) -> Option<Range<usize>> {
    // A late point may shorten a panel selection but must not truncate an edit.
    let mut candidates = markers
        .iter(0)
        .filter(|marker| contains(marker.value.diagnostics(), diagnostic));
    let first = candidates.next()?;
    let to = candidates.fold(first.to, |end, marker| end.max(marker.to));
    Some(first.from..to)
}

pub(super) fn find_next(
    markers: &RangeSet<DiagnosticMarker>,
    after: usize,
) -> Option<Range<usize>> {
    find_selection(markers, None, after).map(|found| found.range)
}

pub(super) fn for_each(
    markers: &RangeSet<DiagnosticMarker>,
    mut visit: impl FnMut(LocatedDiagnostic),
) {
    let mut pending: Vec<LocatedDiagnostic> = Vec::new();
    for marker in markers.iter(0) {
        let diagnostics = marker.value.diagnostics();
        pending.retain_mut(|entry| {
            if contains(diagnostics, &entry.diagnostic) {
                entry.range.end = marker.to;
                true
            } else {
                visit(entry.clone());
                false
            }
        });
        for diagnostic in diagnostics {
            if !pending
                .iter()
                .any(|entry| Arc::ptr_eq(&entry.diagnostic, diagnostic))
            {
                pending.push(LocatedDiagnostic {
                    range: marker.from..marker.to,
                    diagnostic: diagnostic.clone(),
                });
            }
        }
    }
    pending.into_iter().for_each(visit);
}

fn contains(diagnostics: &[Arc<Diagnostic>], wanted: &Arc<Diagnostic>) -> bool {
    diagnostics.iter().any(|d| Arc::ptr_eq(d, wanted))
}
