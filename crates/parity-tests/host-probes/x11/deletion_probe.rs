use codemirror_rs::{
    Compartment, EditorState, Extension, Text, Transaction,
    language_data::json_extension,
    merge::{
        DeletionWidgetConfig, UNIFIED_DELETED_TEXT_RGBA, UnifiedMergeConfig,
        UnifiedMergeDeletionState, unified_merge_deletion_widget, unified_merge_state,
        unified_merge_view,
    },
    theme_one_dark::{Color, one_dark_highlighting},
};
use gpui::{
    Context, FocusHandle, IntoElement, KeyDownEvent, Render, TextAlign, Window, canvas, div, point,
    prelude::*, px, rgb, rgba,
};

const ORIGINAL: &str = "{\n\"alpha\": 12345,\n\"shared\": false\n}";
const PHASES: [&str; 4] = ["initial", "no-changes", "no-syntax", "no-layer"];

pub struct DeletionProbe {
    state: EditorState,
    options: Compartment,
    deletions: UnifiedMergeDeletionState,
    focus: FocusHandle,
    phase: usize,
    reported: bool,
}

impl DeletionProbe {
    fn extensions(phase: usize) -> Extension {
        Extension::group([
            DeletionWidgetConfig {
                highlight_changes: phase != 1,
                syntax_highlight_deletions: phase != 2,
                ..Default::default()
            }
            .extension(),
            if phase == 3 {
                Extension::default()
            } else {
                one_dark_highlighting()
            },
        ])
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let options = Compartment::new();
        let state = EditorState::with_extensions(
            ORIGINAL.replace("alpha", "beta").replace("12345", "67890"),
            Extension::group([
                unified_merge_view(UnifiedMergeConfig::new(Text::new(ORIGINAL))),
                json_extension(),
                options.of(Self::extensions(0)),
            ]),
        )
        .unwrap();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            state,
            options,
            focus,
            deletions: Default::default(),
            phase: 0,
            reported: false,
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.phase = match event.keystroke.key.as_str() {
            "f2" => 1,
            "f3" => 2,
            "f4" => 3,
            "f12" => {
                cx.quit();
                return;
            }
            _ => return,
        };
        self.state
            .update(
                Transaction::default()
                    .with_effects([self.options.reconfigure(Self::extensions(self.phase))]),
            )
            .unwrap();
        self.reported = false;
        cx.notify();
    }
}

impl Render for DeletionProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let block = unified_merge_deletion_widget(&self.state, 0, &self.deletions)
            .unwrap()
            .unwrap();
        let merge = unified_merge_state(&self.state).unwrap().unwrap();
        let row = &block.lines[0];
        let text = merge.original().slice(row.range.clone()).unwrap();
        let runs = row
            .runs
            .iter()
            .map(|run| {
                let mut glyph = super::highlights::run(
                    run.range.len(),
                    Color::from_rgba32(0x000000ff),
                    run.syntax,
                );
                if run.changed {
                    glyph.background_color = Some(rgba(UNIFIED_DELETED_TEXT_RGBA).into());
                }
                glyph
            })
            .collect::<Vec<_>>();
        let line = window
            .text_system()
            .shape_line(text.to_owned().into(), px(22.), &runs, None);
        if !self.reported {
            let runs = row
                .runs
                .iter()
                .map(|run| {
                    format!(
                        "{}..{}:#{:06x}:{}",
                        run.range.start - row.range.start,
                        run.range.end - row.range.start,
                        run.syntax.foreground.map_or(0, |c| c.rgba32() >> 8),
                        u8::from(run.changed)
                    )
                })
                .collect::<Vec<_>>()
                .join("|");
            println!("deletion={} text={text} runs={runs}", PHASES[self.phase]);
            if self.phase == 0 {
                let x = |i| (16. + f32::from(line.x_for_index(i))).round() as i32;
                println!("shape-deletion {} {}", x(9) + 1, x(14) - 1);
            }
            self.reported = true;
        }
        div()
            .relative()
            .size_full()
            .bg(rgb(0xffffff))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        let origin = point(px(16.), px(32.));
                        line.paint_background(origin, px(32.), TextAlign::Left, None, window, cx)
                            .unwrap();
                        line.paint(origin, px(32.), TextAlign::Left, None, window, cx)
                            .unwrap();
                    },
                )
                .size_full(),
            )
            .child(super::scene_marker().bg(rgb(0xc83400 | self.phase as u32)))
    }
}
