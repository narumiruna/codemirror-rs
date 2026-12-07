//! Shape one display paragraph and project its clusters back to source units.
use super::*;

pub(super) struct Shaped {
    pub paragraph: Paragraph,
    units: Vec<(usize, usize, usize)>,
    inline: Vec<(Range<usize>, Decoration<Widget>)>,
}
impl Shaper {
    pub(super) fn shape_line(
        &mut self,
        state: &EditorState,
        runs: &[DisplayRun<Widget>],
        width: f32,
        previous: Option<Paragraph>,
    ) -> Result<Shaped, EditError> {
        let mut text = String::new();
        let mut units = vec![];
        let mut boxes = vec![];
        let mut inline = vec![];
        // Keep start and end positions separately across hidden replacements.
        // Invalid surrogate units paint U+FFFD but still occupy one source unit.
        for run in runs {
            match run {
                DisplayRun::Text(r) => {
                    let mut pos = r.start;
                    for ch in char::decode_utf16(state.text().iter_units(r.clone())?) {
                        let ch = ch.unwrap_or(char::REPLACEMENT_CHARACTER);
                        units.push((text.len(), pos, pos + ch.len_utf16()));
                        pos += ch.len_utf16();
                        text.push(ch);
                    }
                }
                DisplayRun::Widget { range, decoration } => {
                    let [w, h] = widget_size(decoration, width)?;
                    boxes.push(InlineBox {
                        id: inline.len() as u64,
                        kind: InlineBoxKind::InFlow,
                        index: text.len(),
                        width: w,
                        height: h,
                        baseline: None,
                        vertical_align: VerticalAlign::BASELINE,
                    });
                    inline.push((range.clone(), decoration.clone()));
                }
            }
        }
        let p = if let Some(p) =
            previous.filter(|p| p.text == text && p.boxes == boxes && p.width == width)
        {
            p
        } else {
            let mut b = self
                .context
                .ranged_builder(&mut self.fonts, &text, 1., true);
            b.set_base_direction(match self.direction {
                codemirror_view::view::bidi::Direction::Ltr => BaseDirection::Ltr,
                codemirror_view::view::bidi::Direction::Rtl => BaseDirection::Rtl,
            });
            // The surface lays out wrapped lines. A word wider than the box
            // breaks at a cluster instead of hiding the rest of the match.
            b.push_default(StyleProperty::OverflowWrap(parley::OverflowWrap::Anywhere));
            b.push_default(StyleProperty::FontFamily(FontFamily::Source(
                self.style.family.as_str().into(),
            )));
            b.push_default(StyleProperty::FontSize(self.style.size));
            b.push_default(StyleProperty::LineHeight(LineHeight::Absolute(
                self.style.line_height,
            )));
            for bx in &boxes {
                b.push_inline_box(bx.clone());
            }
            let mut layout = b.build(&text);
            layout.break_all_lines(Some(width));
            layout.align(Alignment::Start, AlignmentOptions::default());
            Paragraph {
                text,
                boxes,
                width,
                layout: Rc::new(layout),
            }
        };
        Ok(Shaped {
            paragraph: p,
            units,
            inline,
        })
    }
}
impl Shaped {
    pub(super) fn append_rows(
        &self,
        line_start: usize,
        top: f32,
        rows: &mut Vec<VisualRow>,
        widgets: &mut Vec<WidgetPlacement>,
    ) {
        for line in self.paragraph.layout.lines() {
            let m = line.metrics();
            let mut cells = vec![];
            // Run offsets include preceding inline boxes. Walk graphemes in paint order,
            // including the split advances of ligatures, not one cell per glyph.
            // Chromium places consecutive shaped fragments on its
            // 1/64 CSS-pixel layout grid. Individual character
            // rectangles enclose the fractional glyph advance.
            let mut shift = 0.;
            let mut fragment_ends = vec![];
            for run in line.runs() {
                let mut clusters = run.visual_clusters().peekable();
                let mut x = clusters
                    .peek()
                    .and_then(|c| c.visual_offset())
                    .unwrap_or_default();
                let start = x;
                for cluster in clusters {
                    let bytes = cluster.text_range();
                    let first = self.units.partition_point(|u| u.0 < bytes.start);
                    let end = self.units.partition_point(|u| u.0 < bytes.end);
                    if first < end {
                        cells.push(VisualCell {
                            range: self.units[first].1..self.units[end - 1].2,
                            x: floor_edge(x + shift)..ceil_edge(x + cluster.advance() + shift),
                            rtl: cluster.is_rtl(),
                            kind: CellKind::Text,
                        });
                    }
                    x += cluster.advance();
                }
                let advance = x - start;
                shift += ceil_edge(advance) as f32 - advance;
                fragment_ends.push((x, shift));
            }
            for item in line.items() {
                if let PositionedLayoutItem::InlineBox(b) = item {
                    let (r, d) = &self.inline[b.id as usize];
                    let x = b.x
                        + fragment_ends
                            .iter()
                            .rev()
                            .find(|(end, _)| *end <= b.x)
                            .map_or(0., |(_, shift)| *shift);
                    cells.push(VisualCell {
                        range: r.clone(),
                        x: x.into()..(x + b.width).into(),
                        rtl: false,
                        kind: match d.kind() {
                            DecorationKind::Widget { spec, .. } => CellKind::InlinePoint {
                                side: if spec.side <= 0 {
                                    Assoc::Before
                                } else {
                                    Assoc::After
                                },
                                y: (top + b.y).into()..(top + b.y + b.height).into(),
                            },
                            _ => CellKind::Widget,
                        },
                    });
                    widgets.push((r.clone(), d.clone(), [x, top + b.y, b.width, b.height]));
                }
            }
            cells.sort_by(|a, b| a.x.start.total_cmp(&b.x.start));
            rows.push(VisualRow {
                start: cells
                    .iter()
                    .map(|c| c.range.start)
                    .min()
                    .unwrap_or(line_start),
                content_y: (top + m.content_block_min_coord).into()
                    ..(top + m.content_block_max_coord).into(),
                y: (top + m.block_min_coord).into()..(top + m.block_max_coord).into(),
                cells,
            });
        }
    }
}
fn floor_edge(x: f32) -> f64 {
    (f64::from(x) * 64.).floor() / 64.
}
fn ceil_edge(x: f32) -> f64 {
    (f64::from(x) * 64.).ceil() / 64.
}
