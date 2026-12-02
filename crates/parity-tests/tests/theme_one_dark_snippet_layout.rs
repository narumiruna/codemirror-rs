use codemirror_rs::{
    Compartment, EditorState, Extension, Transaction,
    autocomplete::{
        Snippet, active_snippet, clear_snippet, snippet_state_extension, start_snippet,
    },
    theme_one_dark::{
        Color, SnippetFieldPositionLayout, editor_surface_colors, one_dark_theme,
        snippet_field_position_layout,
    },
};
use serde_json::{Value, json};

const MARKER: u32 = 0x8888_88ff;
const WHITE: Color = Color::from_rgba32(0xffff_ffff);

#[test]
fn empty_snippet_boxes_route_hits_and_paint_like_the_pinned_editor() {
    let rows: Vec<Value> = include_str!("fixtures/one_dark_snippet_layout_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let (scenes, rest) = rows.as_chunks::<4>();
    assert_eq!(scenes.len(), 2);
    assert!(rest.is_empty());
    for (scale, scene) in [1.0, 2.0].into_iter().zip(scenes) {
        let theme = Compartment::new();
        let mut state = EditorState::with_extensions(
            "",
            Extension::group([theme.of(one_dark_theme()), snippet_state_extension()]),
        )
        .unwrap();
        let (insert, session) = Snippet::parse(scene[0]["template"].as_str().unwrap())
            .insert(&state, 0..0, "  ")
            .unwrap();
        state
            .update(insert.with_effects([start_snippet(session.unwrap())]))
            .unwrap();

        let mut sample_boxes = Vec::new();
        for (name, row) in ["one-dark", "light-large", "cleared"]
            .into_iter()
            .zip(&scene[1..])
        {
            assert_eq!(row["name"], name);
            assert_eq!(row["scale"].as_f64(), Some(scale));
            match name {
                "one-dark" => (),
                "light-large" => state
                    .update(
                        Transaction::default()
                            .with_effects([theme.reconfigure(Extension::default())]),
                    )
                    .unwrap(),
                "cleared" => state.update(clear_snippet(&state).unwrap()).unwrap(),
                _ => unreachable!(),
            }
            assert_eq!(row["doc"], state.text().as_str());
            let selection = state.selection().main();
            assert_eq!(
                row["selection"],
                json!([selection.anchor(), selection.head()])
            );

            let font = row["fontPx"].as_f64().unwrap();
            let background = editor_surface_colors(&state)
                .background
                .unwrap_or(WHITE)
                .rgba32();
            assert_eq!(row["raster"]["background"], format!("{background:08x}"));
            let mut raster = Raster {
                stride: (600.0 * scale) as usize,
                pixels: vec![background; (600.0 * 100.0 * scale * scale) as usize],
            };
            let markers = layout_running_fields(&state, font, scale);
            let expected = row["markers"].as_array().unwrap();
            assert_eq!(markers.len(), expected.len(), "{name}");
            if !markers.is_empty() {
                sample_boxes.clear();
            }
            for ((byte, inline_left, layout), expected) in markers.iter().zip(expected) {
                assert_eq!(expected["byte"], *byte);
                let expected_box: [f64; 4] =
                    serde_json::from_value(expected["box"].clone()).unwrap();
                let bounds = layout.bounds;
                let got_box = [
                    bounds.left - inline_left,
                    bounds.top - TEXT_TOP,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                ];
                for (actual, expected) in got_box.into_iter().zip(expected_box) {
                    // Chromium snaps logical layout values below a pixel.
                    assert!(
                        (actual - expected).abs() < 1.0 / 32.0,
                        "{name}: {actual} != {expected}"
                    );
                }
                assert!(
                    (layout.advance_px - expected["advance"].as_f64().unwrap()).abs() < 1.0 / 32.0
                );

                let [left, top, width, height] = expected_box;
                let x = inline_left + left + width / 2.0;
                let y = TEXT_TOP + top;
                let hits = [0.5, (width * scale).round() + 0.5].map(|dy| {
                    markers
                        .iter()
                        .find_map(|(pos, _, mark)| mark.contains(x, y + dy / scale).then_some(*pos))
                });
                assert_eq!(expected["hits"], json!(hits), "{name}: hit the dot and gap");
                assert!(!layout.contains(bounds.right, y));
                assert!(!layout.contains(x, bounds.bottom));

                raster.draw_dotted(*layout, scale);
                sample_boxes.push(device_box(inline_left + left, y, width, height, scale));
            }
            assert_eq!(sample_boxes.len(), 3, "{name}");
            for [x, y, width, height] in &sample_boxes {
                let columns = raster.read_columns(x - 1, *y, width + 2, *height, background);
                assert_eq!(
                    row["raster"]["columns"],
                    json!(columns),
                    "{name}: rendered pixels"
                );
            }
        }
    }
}

const TEXT_TOP: f64 = 8.0;

fn layout_running_fields(
    state: &EditorState,
    font: f64,
    scale: f64,
) -> Vec<(usize, f64, SnippetFieldPositionLayout)> {
    let Some(session) = active_snippet(state) else {
        return Vec::new();
    };
    let mut positions: Vec<_> = session
        .fields()
        .iter()
        .flatten()
        .filter(|range| range.is_empty())
        .map(|range| range.start)
        .collect();
    positions.sort_unstable();
    let mut advance = 0.0;
    positions
        .into_iter()
        .map(|byte| {
            // Use fixed native test metrics. The real host provides shaped text and the displayed row.
            let cells = state.text().as_str()[..byte].chars().count();
            let inline_left = 8.0 + cells as f64 * font / 2.0 + advance;
            let layout = snippet_field_position_layout(inline_left, TEXT_TOP, font, scale).unwrap();
            advance += layout.advance_px;
            (byte, inline_left, layout)
        })
        .collect()
}

fn device_box(x: f64, y: f64, w: f64, h: f64, scale: f64) -> [usize; 4] {
    [x, y, w, h].map(|value| (value * scale).round() as usize)
}

struct Raster {
    stride: usize,
    pixels: Vec<u32>,
}

impl Raster {
    fn draw_dotted(&mut self, layout: SnippetFieldPositionLayout, scale: f64) {
        let b = layout.bounds;
        let [x, y, width, height] =
            device_box(b.left, b.top, b.right - b.left, b.bottom - b.top, scale);
        for offset in (0..height).step_by(2 * width) {
            for row in (y + offset)..(y + height).min(y + offset + width) {
                let start = row * self.stride + x;
                self.pixels[start..start + width].fill(layout.color.rgba32());
            }
        }
    }

    fn read_columns(
        &self,
        x: usize,
        y: usize,
        width: usize,
        height: usize,
        background: u32,
    ) -> Vec<String> {
        (x..x + width)
            .map(|column| {
                (y..y + height)
                    .map(|row| match self.pixels[row * self.stride + column] {
                        MARKER => '#',
                        color if color == background => '.',
                        color => panic!("unexpected native color {color:08x}"),
                    })
                    .collect()
            })
            .collect()
    }
}
