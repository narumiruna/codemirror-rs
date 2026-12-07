//! Render an offscreen WPF TextBox and query Windows ICU during the commands.
//! Compare the Rust transactions with a measured, SHA-512-pinned Chromium view.
#![cfg(windows)]

#[path = "fixtures/native_motion_host.rs"]
mod host;
use host::{Host, hex, side};

use codemirror_commands::utf16 as cmd;
use codemirror_state::{
    Assoc,
    utf16::{EditorSelection, EditorState, Extension, RangeSet, StateConfig, TextInput, UnitRange},
};
use codemirror_view::{
    bidi::Direction,
    view::utf16::{ATOMIC_RANGES, AtomicRange},
};

#[test]
fn windows_layout_and_dictionary_match_pinned_commands() {
    let mut host = Host::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/native_motion.ps1"
    ));
    for line in include_str!("fixtures/native_motion.tsv").lines() {
        let fields: [&str; 9] = line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let [
            command,
            doc,
            starts,
            atoms,
            browser_rows,
            changes,
            after,
            main,
            ranges,
        ] = fields;
        let units: Vec<_> = doc.encode_utf16().collect();
        let ranges_in = starts
            .split(',')
            .map(|x| {
                let (pos, assoc) = match x.split_once(':') {
                    None => (x, None),
                    Some((pos, "-1")) => (pos, Some(Assoc::Before)),
                    _ => panic!("invalid initial caret: {x}"),
                };
                EditorSelection::cursor(pos.parse().unwrap(), assoc, None, None)
            })
            .collect();
        let atoms = atoms
            .split(',')
            .filter(|s| !s.is_empty())
            .map(|s| {
                let (a, b) = s.split_once(':').unwrap();
                UnitRange::new(a.parse().unwrap(), b.parse().unwrap(), AtomicRange)
            })
            .collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::new(ranges_in, 1).unwrap(),
            Extension::group([
                StateConfig::new(&[10], true).into(),
                ATOMIC_RANGES.of(RangeSet::of(atoms, false).unwrap()),
            ]),
        )
        .unwrap();
        let native = host.request(format!("rows {}", hex(&units)));
        let plan = if command.contains("LineBoundary") {
            assert_eq!(native, browser_rows, "rendered line starts");
            let mut rows = cmd::wrapped_text_geometry(&state, |probe, dir| {
                let edge = host
                    .request(format!("edge {probe} {}", side(dir)))
                    .parse()
                    .unwrap();
                Some((
                    edge,
                    if dir == Assoc::After {
                        Assoc::Before
                    } else {
                        Assoc::After
                    },
                ))
            });
            match command {
                "cursorLineBoundaryForward" => {
                    cmd::cursor_line_boundary(&state, Assoc::After, &mut rows)
                }
                "selectLineBoundaryBackward" => {
                    cmd::select_line_boundary(&state, Assoc::Before, &mut rows)
                }
                "deleteLineBoundaryForward" => {
                    cmd::delete_line_boundary(&state, Assoc::After, &mut rows)
                }
                _ => panic!("unknown command {command}"),
            }
        } else {
            let mut geometry = cmd::bidi_subword_geometry(
                &state,
                |_| Direction::Ltr,
                |units, dir| host.word(units, dir),
            );
            match command {
                "cursorSubwordForward" => cmd::cursor_subword(&state, Assoc::After, &mut geometry),
                "selectSubwordBackward" => {
                    cmd::select_subword(&state, Assoc::Before, &mut geometry)
                }
                "deleteGroupForwardWin" => cmd::delete_group_forward_win(&state, &mut geometry),
                _ => panic!("unknown command {command}"),
            }
        }
        .unwrap()
        .unwrap();
        assert_eq!(plan.changes.to_json(), changes, "{command}");
        let state = plan.apply(&state).unwrap().state;
        let sel = state.selection();
        assert_eq!(sel.main_index().to_string(), main);
        let actual = sel
            .ranges()
            .iter()
            .map(|r| {
                let assoc = match r.assoc() {
                    None => 0,
                    Some(Assoc::After) => 1,
                    Some(Assoc::Before) => -1,
                };
                format!("{}:{}:{assoc}", r.anchor(), r.head())
            })
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(actual, ranges, "{command}");
        let output = state.text().to_units();
        assert_eq!(output, after.encode_utf16().collect::<Vec<_>>());
        let main = sel.main();
        let doc = hex(&output);
        let presented = host.request(format!("present {doc} {} {}", main.anchor(), main.head()));
        assert_eq!(
            presented,
            format!("{doc} {} {}", main.from(), main.to() - main.from()),
            "{command}: WPF text and primary selection"
        );
    }
}
