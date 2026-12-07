use std::ops::Range;

mod estimated;
mod measurements;
pub use estimated::{WrappedMergeAnchor, estimated_wrap_heights};
pub use measurements::Utf16WrapMeasurements;

use crate::utf16::Text;

use super::{MergePaneGeometry, MergeSpacer, Side, Utf16MergeSession};

/// Native vertical layout of both documents in one scroll container. All
/// dimensions use the host's layout unit. Coordinates do not include padding.
#[derive(Debug)]
pub struct WrappedMergeLayout {
    pub panes: [WrappedMergePane; 2],
    /// The single scroll offset to apply to both columns (never a line ratio).
    pub scroll_top: f64,
    pub content_height: f64,
}

#[derive(Debug)]
pub struct WrappedMergePane {
    /// Spacers before alignment anchors and an optional spacer after EOF.
    pub spacers: Vec<MergeSpacer>,
    /// Inclusive UTF-16 endpoints of the lines intersecting the viewport.
    pub viewport: Range<usize>,
    /// Text tops after installing spacers, indexed by zero-based stored line.
    pub line_tops: Vec<f64>,
    // Tops before any spacer at that line. Used for scroll anchors.
    block_tops: Vec<f64>,
}

struct Pane<'a> {
    doc: &'a Text,
    // Unspaced line tops, followed by content height.
    tops: Vec<f64>,
}

impl<'a> Pane<'a> {
    fn new(doc: &'a Text, heights: &[f64]) -> Option<Self> {
        if doc.line_count() != heights.len() {
            return None;
        }
        let mut tops = Vec::with_capacity(heights.len() + 1);
        let mut top = 0.0;
        for &height in heights {
            if !height.is_finite() || height < 0.0 {
                return None;
            }
            tops.push(top);
            top += height;
        }
        tops.push(top);
        top.is_finite().then_some(Self { doc, tops })
    }

    fn project(&self, spacers: Vec<MergeSpacer>) -> Option<(WrappedMergePane, Vec<f64>)> {
        let mut blocks = self.tops.clone();
        let mut before = vec![0.0; blocks.len()];
        for spacer in &spacers {
            let slot = if spacer.after {
                blocks.len() - 1
            } else {
                self.doc.line_at(spacer.position)?.number - 1
            };
            before[slot] += spacer.height.max(0.0);
        }
        let mut offset = 0.0;
        let mut line_tops = Vec::with_capacity(blocks.len());
        for (block, spacer) in blocks.iter_mut().zip(before) {
            *block += offset;
            offset += spacer;
            line_tops.push(*block + spacer);
        }
        // Include the trailing spacer in the scroll extent, not in the text.
        *blocks.last_mut()? = line_tops.pop()?;
        Some((
            WrappedMergePane {
                spacers,
                viewport: 0..0,
                line_tops,
                block_tops: blocks[..blocks.len() - 1].to_vec(),
            },
            blocks,
        ))
    }

    fn viewport(&self, blocks: &[f64], top: f64, height: f64) -> Option<Range<usize>> {
        let ends = &blocks[1..];
        let first = ends.partition_point(|&end| end <= top).min(ends.len() - 1);
        let last = blocks[..ends.len()].partition_point(|&start| start < top + height);
        Some(self.doc.line(first + 1)?.range.start..self.doc.line(last.max(first + 1))?.range.end)
    }
}

impl Utf16MergeSession {
    /// Align the current snapshots from native measurements, including soft
    /// wraps. Supply one unspaced height per stored line in A, B order. Zero
    /// means hidden. Both pane origins must be at the same height. Call again
    /// after an accepted edit, scroll, resize, or change in measured heights.
    /// Use the returned offset for the shared scroll container. Do not add
    /// previous spacer heights to the input. For virtual or split line blocks
    /// with independently measured origins, use [`Self::plan_alignment`].
    pub fn wrapped_layout(
        &self,
        heights: [&[f64]; 2],
        scroll_top: f64,
        viewport_height: f64,
    ) -> Option<WrappedMergeLayout> {
        if !scroll_top.is_finite() || !viewport_height.is_finite() || viewport_height <= 0.0 {
            return None;
        }
        let panes = [
            Pane::new(self.state(Side::A).text(), heights[0])?,
            Pane::new(self.state(Side::B).text(), heights[1])?,
        ];
        let measure = |starts: [usize; 2]| {
            let geometry = std::array::from_fn(|i| MergePaneGeometry {
                document_top: 0.0,
                content_height: *panes[i].tops.last().unwrap(),
                spacers: &[],
                viewport_start: starts[i],
            });
            let [a, b] = self.plan_alignment(geometry, |side, pos| {
                let p = &panes[usize::from(side == Side::B)];
                Some(p.tops[p.doc.line_at(pos)?.number - 1])
            })?;
            let [(a, a_blocks), (b, b_blocks)] = [
                panes[0].project(a.unwrap_or_default())?,
                panes[1].project(b.unwrap_or_default())?,
            ];
            let content_height = a_blocks.last()?.max(*b_blocks.last()?);
            if !content_height.is_finite() {
                return None;
            }
            let scroll_top = scroll_top.clamp(0.0, (content_height - viewport_height).max(0.0));
            let mut result = WrappedMergeLayout {
                panes: [a, b],
                scroll_top,
                content_height,
            };
            for (i, blocks) in [a_blocks, b_blocks].iter().enumerate() {
                result.panes[i].viewport =
                    panes[i].viewport(blocks, scroll_top, viewport_height)?;
            }
            Some(result)
        };
        let aligned = measure([0, 0])?;
        let starts = aligned.panes.each_ref().map(|p| p.viewport.start);
        // The pin adds a sync point inside a long unchanged span at the
        // viewport. Use the *aligned* geometry to locate this second anchor.
        if starts.contains(&0) || panes[0].doc.len() <= 1000 {
            Some(aligned)
        } else {
            measure(starts)
        }
    }
}
