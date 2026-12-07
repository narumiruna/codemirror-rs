use super::*;
use codemirror_rs::utf16::{
    EditorSelection,
    commands::{LineBoundaryGeometry, SubwordGeometry, number_bidi_geometry},
};
use std::ops::Range;
pub(super) fn horizontal(s: &numeric::EditorState) -> impl SubwordGeometry + '_ {
    number_bidi_geometry(s, |_| Direction::Ltr, |_, _| None).unwrap()
}
pub(super) struct Edges<'a>(pub(super) &'a numeric::Text);
impl LineBoundaryGeometry for Edges<'_> {
    fn line_block_at(&mut self, p: usize) -> Option<Range<usize>> {
        let l = self.0.line_at(p as f64).ok()?;
        Some(l.from as usize..l.to as usize)
    }
    fn move_to_boundary(&mut self, r: SelectionRange, d: Assoc, _: bool) -> Option<SelectionRange> {
        let b = self.line_block_at(r.head())?;
        Some(EditorSelection::cursor(
            if d == Assoc::After { b.end } else { b.start },
            Some(d),
            None,
            None,
        ))
    }
}
struct Hits<'a>(std::slice::Iter<'a, Value>, &'a Value, &'a Value);
impl VerticalGeometry for Hits<'_> {
    fn move_vertically(
        &mut self,
        r: SelectionRange,
        dir: Assoc,
        distance: Option<f64>,
    ) -> Option<SelectionRange> {
        let h = self.0.next().expect("uncaptured vertical motion");
        assert_eq!(h[0], r.head());
        assert_eq!(h[1], dir == Assoc::After);
        assert_eq!(h[2].as_f64(), distance);
        Some(EditorSelection::cursor(
            h[3].as_u64()? as usize,
            side(&h[4]),
            None,
            h[5].as_f64(),
        ))
    }
    fn page_viewport(&mut self) -> Option<PageViewport> {
        if self.1.is_null() {
            return Some(PageViewport {
                window_height: 437.,
                ..Window.page_viewport()?
            });
        }
        Some(PageViewport {
            client_height: self.1[0].as_f64()?,
            scroll_height: self.1[1].as_f64()?,
            window_height: self.1[2].as_f64()?,
            default_line_height: self.1[3].as_f64()?,
            margin_top: 0.,
            margin_bottom: 0.,
        })
    }
    fn page_scroll_geometry(
        &mut self,
        head: usize,
    ) -> Option<codemirror_rs::utf16::commands::PageScrollGeometry> {
        let v = self.2;
        assert_eq!(v[0], head);
        Some(codemirror_rs::utf16::commands::PageScrollGeometry {
            scroll_top: v[1].as_f64()?,
            scroll_bottom: v[2].as_f64()?,
            caret_top: v[3].as_f64()?,
            caret_bottom: v[4].as_f64()?,
        })
    }
}
fn side(v: &Value) -> Option<Assoc> {
    match v.as_i64() {
        Some(-1) => Some(Assoc::Before),
        Some(1) => Some(Assoc::After),
        _ => None,
    }
}
#[test]
fn unavailable_hits_cannot_publish_part_of_a_signed_move() {
    use codemirror_rs::utf16::commands::GroupGeometry;
    struct Short(usize);
    impl GroupGeometry for Short {
        fn move_by_char(
            &mut self,
            _: SelectionRange,
            _: Assoc,
            _: &mut dyn FnMut(&[u16]) -> bool,
        ) -> Option<SelectionRange> {
            unreachable!()
        }
        fn move_single_char(&mut self, r: SelectionRange, _: Assoc) -> Option<SelectionRange> {
            self.0 += 1;
            (self.0 == 1).then_some(EditorSelection::cursor(r.head() + 1, None, None, None))
        }
    }
    let wire = json!({"doc":"ab\ncd\nef","selection":{"ranges":[{"anchor":-2,"head":0},{"anchor":6,"head":1}],"main":1}});
    let ext = Extension::group([
        StateConfig::new(&[], true).into(),
        keymap_input(vec![KeyBinding::new("F2", CommandId::SelectCharRight)]),
    ]);
    let mut view = EditorView::new(
        numeric::EditorState::from_json_with_extensions(&wire.to_string(), ext, &[]).unwrap(),
    );
    let same = view.state().snapshot_identity();
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let key = KeyEvent::new("F2", Default::default());
    let mut hits = Short(0);
    let absent = keys
        .dispatch_number(
            &mut view,
            "editor",
            key,
            Duration::ZERO,
            CommandGeometry {
                main_direction: Some(Direction::Ltr),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!absent.key.handled && absent.update.is_none());
    assert!(same.matches(view.state()));
    assert!(
        keys.dispatch_number(
            &mut view,
            "editor",
            key,
            Duration::ZERO,
            CommandGeometry {
                main_direction: Some(Direction::Ltr),
                horizontal: Some(&mut hits),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert_eq!(hits.0, 2);
    assert!(same.matches(view.state()));
}

#[test]
fn commands_from_signed_anchors_and_measurable_heads() {
    let mut mixed_commands = Vec::new();
    for row in include_str!("../../../commands/tests/fixtures/projected_motion/number_heads.jsonl")
        .lines()
        .map(data)
    {
        let steps = row["steps"].as_array().unwrap();
        let is_json = row["config"] == "json";
        let doc = if row["config"] == "markers" {
            "ab\nXX\nef\ngh\nij"
        } else if is_json {
            "[]\n{}\n42\n[]\n{}"
        } else if row["config"] == "rtl" {
            "אב\ncd\nef\ngh\nij"
        } else {
            "ab\ncd\nef\ngh\nij"
        };
        let first_head = if row["config"] == "mixed" {
            mixed_commands.push(steps[1][0].as_str().unwrap().to_owned());
            9
        } else {
            11
        };
        let start = json!({"doc":doc,"selection":{"ranges":[{"anchor":9,"head":first_head},{"anchor":1,"head":2}],"main":usize::from(row["config"]=="scroll")}});
        let cmds = steps.iter().skip(1).enumerate().map(|(i, s)| {
            KeyBinding::new(
                format!("F{}", i + 1),
                *CommandId::ALL
                    .iter()
                    .find(|id| id.upstream_name() == s[0])
                    .unwrap(),
            )
        });
        let ext = Extension::group([
            if row["config"] == "markers" {
                use codemirror_rs::utf16::{
                    LanguageData, commands::CommentTokens, language_data_provider_number,
                };
                use std::sync::Arc;
                language_data_provider_number(|_, _, _| {
                    vec![Arc::new(LanguageData::default().with_shared(
                        "commentTokens",
                        Arc::new(CommentTokens {
                            line: Some(vec![47; 2]),
                            block: Some((vec![88], vec![88])),
                        }),
                    ))]
                })
            } else if is_json {
                codemirror_rs::language::json::json_extension_utf16()
            } else if row["config"] == "atoms" {
                use codemirror_rs::utf16::{
                    RangeSet, UnitRange,
                    view::{ATOMIC_RANGES, AtomicRange},
                };
                ATOMIC_RANGES
                    .of(RangeSet::of(vec![UnitRange::new(0, 2, AtomicRange)], false).unwrap())
            } else {
                Default::default()
            },
            history(Default::default()),
            StateConfig::new(&[], true).into(),
            keymap_input(default_keymap().into_iter().chain(cmds).collect()),
        ]);
        let mut view = EditorView::new(
            numeric::EditorState::from_json_with_extensions(&start.to_string(), ext, &[]).unwrap(),
        );
        let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
        for (i, s) in steps.iter().enumerate() {
            let state = view.state().clone();
            let dir = if row["rtl"] == true {
                Direction::Rtl
            } else {
                Direction::Ltr
            };
            let mut hor = number_bidi_geometry(&state, |_| dir, |_, _| None).unwrap();
            let mut sub = number_bidi_geometry(&state, |_| dir, |_, _| None).unwrap();
            let mut boundary = Edges(state.snapshot().text());
            let mut vertical = Hits(s[5].as_array().unwrap().iter(), &row["viewport"], &s[6]);
            let key = if i == 0 {
                "ArrowUp".to_owned()
            } else {
                format!("F{i}")
            };
            let out = keys.dispatch_number(
                &mut view,
                "editor",
                KeyEvent::new(
                    &key,
                    KeyModifiers {
                        alt: i == 0,
                        ..Default::default()
                    },
                ),
                Duration::from_millis(1000 + i as u64 * 10),
                CommandGeometry {
                    main_direction: Some(dir),
                    horizontal: Some(&mut hor),
                    subword: Some(&mut sub),
                    vertical: Some(&mut vertical),
                    line_boundary: Some(&mut boundary),
                    ..Default::default()
                },
            );
            let render_error = s[1] == "RangeError" && !s[4].as_array().unwrap().is_empty();
            if render_error {
                assert_eq!(row["config"], "scroll");
                assert!(matches!(
                    s[0].as_str(),
                    Some("moveLineUp" | "selectSyntaxRight")
                ));
            }
            if s[1] == "RangeError" && !render_error {
                assert!(out.is_err(), "{s}");
                assert!(state.snapshot_identity().matches(view.state()));
            } else {
                let out = out.unwrap_or_else(|e| panic!("{} {s}: {e}", row["config"]));
                assert_eq!(out.key.handled, render_error || s[1] == true, "{s}");
                if row["config"] == "scroll" {
                    let effects = out
                        .update
                        .iter()
                        .flat_map(|u| {
                            u.transaction
                                .effects
                                .iter()
                                .filter_map(codemirror_rs::utf16::view::numeric::scroll_target)
                        })
                        .map(|t| {
                            assert_eq!(t.y, codemirror_rs::view::ScrollStrategy::Start);
                            (t.range.head(), t.y_margin)
                        })
                        .collect::<Vec<_>>();
                    let want = s[7]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| (v[0].as_f64().unwrap(), v[2].as_f64().unwrap()))
                        .collect::<Vec<_>>();
                    assert_eq!(effects, want, "{s}");
                }
                let tr: Vec<_> = out
                    .update
                    .iter()
                    .map(|u| {
                        let t = &u.transaction;
                        json!([
                            data(&t.changes.to_json().unwrap()),
                            t.selection.is_some(),
                            t.scroll_into_view,
                            t.annotation(Transaction::user_event_annotation())
                        ])
                    })
                    .collect();
                assert_eq!(json!(tr), s[4], "{s}");
            }
            assert!(vertical.0.next().is_none(), "{s}");
            let sel = view.state().snapshot().selection();
            assert_eq!(sel.main_index(), s[2].as_f64().unwrap(), "{s}");
            assert_eq!(sel.ranges().len(), s[3].as_array().unwrap().len(), "{s}");
            for (r, w) in sel.ranges().iter().zip(s[3].as_array().unwrap()) {
                let r = r.unwrap();
                assert_eq!(
                    (
                        r.anchor(),
                        r.head(),
                        r.assoc(),
                        r.bidi_level().map(u64::from),
                        r.goal_column
                    ),
                    (
                        w[0].as_f64().unwrap(),
                        w[1].as_f64().unwrap(),
                        side(&w[2]),
                        w[3].as_u64(),
                        w[4].as_f64()
                    ),
                    "{s}"
                );
            }
        }
    }
    assert_eq!(
        mixed_commands,
        [
            "cursorCharRight",
            "cursorGroupRight",
            "cursorSubwordForward",
            "cursorLineDown",
            "cursorPageDown",
            "cursorPageUp",
            "addCursorBelow",
            "selectCharLeft",
        ]
    );
}
