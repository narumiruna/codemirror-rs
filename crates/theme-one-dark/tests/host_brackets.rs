use codemirror_language::HighlightPaintRoot;
use codemirror_theme_one_dark::{MatchPaint, MatchPaintRole};

// Replay the same mounted modules on each state API. Local paint must not
// change when another editor joins or leaves the shared root.
macro_rules! replay {
    ($state:expr) => {{
        let state = $state;
        let host = |matching, nonmatching| {
            Extension::group(
                [
                    (MatchPaintRole::MatchingBracket, matching),
                    (MatchPaintRole::NonmatchingBracket, nonmatching),
                ]
                .map(|(role, rgba)| {
                    override_match_paint(
                        role,
                        MatchPaint {
                            background: Some(Color::from_rgba32(rgba)),
                            outline: None,
                        },
                    )
                }),
            )
        };
        let a = host(0x123456ff, 0xabcdefff);
        let b = host(0x2468acff, 0);
        let bare = state(Extension::default());
        let themed = state(Extension::group([a.clone(), b.clone(), one_dark()]));
        let removed = state(Extension::group([a.clone(), b.clone()]));
        let mut root = HighlightPaintRoot::default();
        let mut peer = None;
        let mut local_after_removal = Vec::new();
        for line in include_str!("fixtures/host_brackets.tsv").lines() {
            let mut row = line.split('\t');
            let step = row.next().unwrap();
            match step {
                "bare" => mount_highlight_root(&mut root, &bare),
                "theme" => update_highlight_root(&mut root, &bare, &themed),
                "removed" => update_highlight_root(&mut root, &themed, &removed),
                "reordered" => {
                    let other = state(Extension::group([b.clone(), a.clone()]));
                    mount_highlight_root(&mut root, &other);
                    peer = Some(other);
                }
                "closed" => drop(peer.take().unwrap()),
                "stock" => {
                    mount_highlight_root(&mut root, &state(bracket_matching(Default::default())))
                }
                _ => panic!("unexpected step {step}"),
            }
            let target = match step {
                "bare" => &bare,
                "theme" => &themed,
                _ => &removed,
            };
            let rgba = |color: Option<Color>| {
                if step == "bare" {
                    assert!(color.is_none());
                    0
                } else {
                    color.expect("mounted declaration").rgba32()
                }
            };
            let samples = [(true, false), (false, false), (true, true), (false, true)];
            let shared = samples
                .map(|(m, f)| rgba(bracket_match_paint_in_root(&root, target, m, f).background));
            let local = samples.map(|(m, f)| rgba(bracket_match_paint(target, m, f).background));
            let expected: Vec<_> = row
                .map(|hex| u32::from_str_radix(hex, 16).unwrap())
                .collect();
            assert_eq!(shared.as_slice(), expected, "shared: {step}");
            if step == "removed" {
                local_after_removal = expected.clone();
            }
            assert_eq!(
                local.as_slice(),
                if matches!(step, "bare" | "theme") {
                    &expected
                } else {
                    &local_after_removal
                },
                "local: {step}"
            );
        }
    }};
}

#[test]
fn byte_host_brackets() {
    use codemirror_language::language::brackets::bracket_matching;
    use codemirror_state::{EditorState, Extension};
    use codemirror_theme_one_dark::*;
    replay!(|ext| EditorState::with_extensions("()", ext).unwrap());
}

#[test]
fn utf16_host_brackets() {
    use codemirror_language::utf16::bracket_matching;
    use codemirror_state::utf16::{EditorSelection, EditorState, Extension, TextInput};
    use codemirror_theme_one_dark::utf16::*;
    replay!(|ext| EditorState::new_with_extensions(
        TextInput::Units(&[40, 41]),
        EditorSelection::single(0, 0),
        ext
    )
    .unwrap());
}
