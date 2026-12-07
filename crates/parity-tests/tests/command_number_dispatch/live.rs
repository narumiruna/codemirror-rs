//! Shared oracle for real WPF and X11 controls. Each control arranges the
//! current document, delivers the chord, and measures its own caret and hit.
use codemirror_rs::{
    Assoc,
    commands::bindings::default_keymap,
    utf16::{
        Extension, SelectionRange, StateConfig,
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        commands::{
            MeasuredVerticalLayout, PageViewport, VerticalGeometry, measured_vertical_step_in,
            number_bidi_geometry,
        },
        numeric,
        view::{
            keymap::{KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
            numeric::EditorView,
        },
    },
    view::bidi::Direction,
};
use serde_json::{Value, json};
use std::time::Duration;
pub(super) trait Host: MeasuredVerticalLayout {
    fn arrange(&mut self, lines: &[Vec<u16>]);
    fn key(&mut self, chord: &str) -> (String, KeyModifiers);
    fn window_height(&self) -> f64;
}
struct Rows<'a, H>(&'a mut H, usize);
impl<H: Host> VerticalGeometry for Rows<'_, H> {
    fn move_vertically(
        &mut self,
        start: SelectionRange,
        d: Assoc,
        distance: Option<f64>,
    ) -> Option<SelectionRange> {
        measured_vertical_step_in(self.1, start, d, distance, self.0)
    }
    fn page_viewport(&mut self) -> Option<PageViewport> {
        let (r, h) = self.0.frame();
        Some(PageViewport {
            client_height: r.bottom - r.top,
            scroll_height: r.bottom - r.top,
            window_height: self.0.window_height(),
            default_line_height: h,
            margin_top: 0.,
            margin_bottom: 0.,
        })
    }
}
pub(super) fn run(host: &mut impl Host, platform: KeyPlatform) {
    let mut count = 0;
    for row in include_str!("../../../commands/tests/fixtures/projected_motion/number_heads.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
    {
        let steps = row["steps"].as_array().unwrap();
        if row["config"] != "plain"
            || steps.len() < 4
            || steps[1][0] != "selectSyntaxRight"
            || !["selectCharRight", "selectLineDown", "selectPageDown"]
                .contains(&steps[2][0].as_str().unwrap())
            || steps[3][0] == "undoSelection"
        {
            continue;
        }
        count += 1;
        let ext = Extension::group([
            StateConfig::new(&[], true).into(),
            keymap_input(default_keymap()),
        ]);
        let mut view=EditorView::new(numeric::EditorState::from_json_with_extensions(&json!({"doc":"ab\ncd\nef\ngh\nij","selection":{"ranges":[{"anchor":9,"head":11},{"anchor":1,"head":2}],"main":0}}).to_string(),ext,&[]).unwrap());
        let mut keys = CommandKeyDispatcher::new(platform);
        let mut goal = None;
        for step in steps {
            let chord = match step[0].as_str().unwrap() {
                "moveLineUp" => "Alt-ArrowUp",
                "selectSyntaxRight" => "Shift-Alt-ArrowRight",
                "selectCharRight" => "Shift-ArrowRight",
                "selectCharLeft" => "Shift-ArrowLeft",
                "selectLineDown" => "Shift-ArrowDown",
                "selectLineUp" => "Shift-ArrowUp",
                "selectPageDown" => "Shift-PageDown",
                "selectPageUp" => "Shift-PageUp",
                s => panic!("{s}"),
            };
            let source = view.state().clone();
            let text = source.snapshot().text();
            host.arrange(&text.to_lines());
            let (name, mods) = host.key(chord);
            let mut horizontal =
                number_bidi_geometry(&source, |_| Direction::Ltr, |_, _| None).unwrap();
            let result = keys
                .dispatch_number(
                    &mut view,
                    "editor",
                    KeyEvent::new(&name, mods),
                    Duration::from_secs(1),
                    CommandGeometry {
                        horizontal: Some(&mut horizontal),
                        main_direction: Some(Direction::Ltr),
                        vertical: Some(&mut Rows(host, text.length() as usize)),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(result.command.is_some(), step[1], "{chord}");
            let sel = view.state().snapshot().selection();
            assert_eq!(sel.main_index(), step[2].as_f64().unwrap());
            assert_eq!(sel.ranges().len(), step[3].as_array().unwrap().len());
            for (r, w) in sel.ranges().iter().zip(step[3].as_array().unwrap()) {
                let r = r.unwrap();
                assert_eq!(
                    (r.anchor(), r.head()),
                    (w[0].as_f64().unwrap(), w[1].as_f64().unwrap()),
                    "{chord}"
                );
                let assoc = match r.assoc() {
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                    None => 0,
                };
                assert_eq!(w[2], assoc, "{chord}");
                assert_eq!(w[3].as_u64(), r.bidi_level().map(u64::from), "{chord}");
                if w[4].is_null() {
                    assert!(r.goal_column.is_none(), "{chord}")
                } else {
                    assert_eq!(
                        r.goal_column,
                        Some(*goal.get_or_insert(r.goal_column.expect("measured goal")))
                    );
                }
            }
        }
    }
    assert_eq!(count, 3);
}
