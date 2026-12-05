use std::ops::Range;

use crate::{
    Assoc,
    language::{html::HtmlDocument, markdown::MarkdownMount},
};

use super::NativeSyntax;

/// Map the compact HTML tree in a template back to original byte positions.
pub(crate) struct HtmlProjection<'a> {
    pub document: &'a HtmlDocument,
    segments: Vec<Segment>,
}

pub(super) struct Segment {
    pub source: Range<usize>,
    pub html: Range<usize>,
}

impl<'a> HtmlProjection<'a> {
    pub fn new(syntax: &'a NativeSyntax) -> Option<Self> {
        let (document, ranges) = match syntax {
            NativeSyntax::Jinja(doc) => {
                let html = doc.html()?;
                (
                    html.document(),
                    html.source_ranges(0..html.document().text().len())?,
                )
            }
            NativeSyntax::Liquid(doc) => {
                let html = doc.html()?;
                (
                    html.document(),
                    html.ranges()
                        .iter()
                        .map(|range| range.source.clone())
                        .collect(),
                )
            }
            NativeSyntax::Php(doc) => {
                let html = doc.html()?;
                (
                    html.document(),
                    html.source_ranges(0..html.document().text().len())?,
                )
            }
            _ => return None,
        };
        Some(Self::from_ranges(document, ranges))
    }

    pub fn from_markdown(mount: &'a MarkdownMount) -> Option<Self> {
        let NativeSyntax::Html(document) = mount.syntax() else {
            return None;
        };
        Some(Self::from_ranges(document, mount.source_ranges()))
    }

    fn from_ranges(
        document: &'a HtmlDocument,
        ranges: impl IntoIterator<Item = Range<usize>>,
    ) -> Self {
        let mut segments: Vec<Segment> = Vec::new();
        let mut end = 0;
        for source in ranges {
            let start = end;
            end += source.len();
            if let Some(last) = segments
                .last_mut()
                .filter(|seg| seg.source.end == source.start)
            {
                last.source.end = source.end;
                last.html.end = end;
            } else {
                segments.push(Segment {
                    source,
                    html: start..end,
                });
            }
        }
        Self { document, segments }
    }

    pub(crate) fn contains(&self, position: usize, side: Assoc) -> bool {
        self.at(position, side).is_some()
    }

    pub(super) fn at(&self, position: usize, side: Assoc) -> Option<(&Segment, usize)> {
        let index = self.segments.partition_point(|seg| {
            seg.source.end < position || (side == Assoc::After && seg.source.end == position)
        });
        let segment = self.segments.get(index)?;
        let delta = position.checked_sub(segment.source.start)?;
        if delta == 0 && side == Assoc::Before {
            return None;
        }
        let projected = segment.html.start + delta;
        self.document
            .text()
            .is_char_boundary(projected)
            .then_some((segment, projected))
    }

    /// Map only one contiguous span. Use this for text copied or replaced by edits.
    pub fn source(&self, range: Range<usize>) -> Option<Range<usize>> {
        let index = self
            .segments
            .partition_point(|seg| seg.html.end <= range.start);
        let segment = self.segments.get(index)?;
        (range.end <= segment.html.end).then(|| {
            let from = segment.source.start + (range.start - segment.html.start);
            from..from + range.len()
        })
    }

    /// Map an HTML range to its original pieces, without including template gaps.
    /// Keep an empty body at the end of its opening tag.
    pub(super) fn source_ranges(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = Range<usize>> + '_ {
        let first = self
            .segments
            .partition_point(|seg| seg.html.end <= range.start);
        let empty = range.is_empty();
        self.segments[first..]
            .iter()
            .take_while(move |seg| !empty && seg.html.start < range.end)
            .map(move |seg| {
                let start = range.start.max(seg.html.start) - seg.html.start;
                let end = range.end.min(seg.html.end) - seg.html.start;
                seg.source.start + start..seg.source.start + end
            })
            .chain(empty.then(|| {
                let at = self.source_boundary(range.start, Assoc::Before);
                at..at
            }))
    }

    /// Map an HTML boundary. A gap has a different source position on each side.
    pub(super) fn source_boundary(&self, at: usize, side: Assoc) -> usize {
        let index = self.segments.partition_point(|seg| {
            seg.html.end < at || (seg.html.end == at && side == Assoc::After)
        });
        let seg = self
            .segments
            .get(index)
            .or_else(|| self.segments.last())
            .expect("HTML projection has at least one segment");
        seg.source.start + (at - seg.html.start)
    }

    /// Project a source position to HTML, collapsing gaps to their boundaries.
    pub fn project_boundary(&self, position: usize) -> usize {
        let index = self
            .segments
            .partition_point(|seg| seg.source.end <= position);
        self.segments
            .get(index)
            .map_or(self.document.text().len(), |segment| {
                segment.html.start + position.saturating_sub(segment.source.start)
            })
    }

    /// Map a nonempty HTML node to its enclosing source interval. This can
    /// span a template gap. Use it for selection, not text edits.
    pub fn selection_bounds(&self, range: Range<usize>) -> Option<Range<usize>> {
        if range.is_empty() {
            return None;
        }
        let first = self.segments.get(
            self.segments
                .partition_point(|seg| seg.html.end <= range.start),
        )?;
        let last = self.segments.get(
            self.segments
                .partition_point(|seg| seg.html.end < range.end),
        )?;
        let start = first.source.start + (range.start - first.html.start);
        let end = last.source.start + (range.end - last.html.start);
        Some(start..end)
    }
}
