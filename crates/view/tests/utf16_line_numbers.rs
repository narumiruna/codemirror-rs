use std::{
    fmt::Write,
    ops::RangeInclusive,
    sync::{Arc, Mutex},
};

use codemirror_state::{
    ConfigurationError, EditError, RangeValue,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
        RangeSet, SelectionRange, StateConfig, Text, TextInput, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{
    active_lines::highlight_active_line_gutter,
    line_numbers::{
        LINE_NUMBER_MARKERS, LineNumberConfig, LineNumberFormatter, LineNumberMarker,
        LineNumberProjection, line_number_projection, line_numbers,
    },
};

fn decimal() -> Extension {
    line_numbers(LineNumberConfig::default())
}

fn state(text: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn stored(numbers: Extension) -> Result<EditorState, EditError> {
    let doc = Text::from_lines(&[
        &[65, 13, 10, 0xd83d, 0xde00, 0xd800],
        &[],
        &[0xdc00, 10, 120, 13],
        &[],
    ])
    .unwrap();
    let selection = EditorSelection::new(
        [(4, 4), (5, 6), (7, 7), (12, 10), (13, 13)]
            .into_iter()
            .map(|(anchor, head)| SelectionRange::new(anchor, head))
            .collect(),
        0,
    )
    .unwrap();
    let markers = |input: &[(usize, &str, Option<&[u16]>)]| {
        LINE_NUMBER_MARKERS.of(Arc::new(
            RangeSet::of(
                input
                    .iter()
                    .map(|&(from, class, content)| {
                        LineNumberMarker {
                            element_class: class.into(),
                            content: content.map(<[u16]>::to_vec),
                        }
                        .range(from, from)
                    })
                    .collect(),
                false,
            )
            .unwrap(),
        ))
    };
    EditorState::new_with_extensions(
        TextInput::Text(&doc),
        selection,
        Extension::group([
            StateConfig::new(&[124, 124], true).into(),
            highlight_active_line_gutter(),
            markers(&[
                (0, "local", None),
                (
                    4,
                    "interior",
                    Some(&[0x69, 0x67, 0x6e, 0x6f, 0x72, 0x65][..]),
                ),
                (7, "empty", Some(&[])),
                (8, "first", Some(&[0xdc00])),
                (8, "second", Some(&[0xd800])),
            ]),
            markers(&[(8, "early", None)]).with_precedence(Precedence::High),
            numbers,
        ]),
    )
}

fn hex(output: &mut String, units: &[u16]) {
    for unit in units {
        write!(output, "{unit:04x}").unwrap();
    }
}

fn snapshot(output: &mut String, name: &str, state: &EditorState, lines: RangeInclusive<usize>) {
    write!(output, "{name}\t").unwrap();
    if let Some(column) = line_number_projection(state, lines).unwrap() {
        write!(output, "{}\t", LineNumberProjection::CLASS).unwrap();
        hex(output, &column.spacer);
        for row in column.rows {
            write!(output, "\t{}:{}:", row.line_number, row.from).unwrap();
            for (index, marker) in row.markers.iter().enumerate() {
                if index > 0 {
                    output.push(',');
                }
                write!(output, "{}=", marker.element_class).unwrap();
                match &marker.content {
                    Some(units) => hex(output, units),
                    None => output.push('-'),
                }
            }
        }
    } else {
        output.push_str("off");
    }
    output.push('\n');
}

#[test]
fn replays_verified_stock_line_numbers_in_exact_units() {
    let mut output = String::new();
    snapshot(
        &mut output,
        "inactive",
        &stored(Extension::default()).unwrap(),
        1..=1,
    );
    snapshot(
        &mut output,
        "empty",
        &state(&Text::default(), decimal()),
        1..=1,
    );
    let numbers = stored(decimal()).unwrap();
    snapshot(&mut output, "stored", &numbers, 1..=4);
    snapshot(&mut output, "requested", &numbers, 2..=3);
    snapshot(
        &mut output,
        "spacer-only",
        &numbers,
        RangeInclusive::new(5, 4),
    );

    let slot = Compartment::new();
    let mut configured =
        stored(Extension::group([decimal(), slot.of(Extension::default())])).unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let observed = calls.clone();
    let format: LineNumberFormatter = Arc::new(move |n, state| {
        observed.lock().unwrap().push(n);
        if n == 1 {
            return Vec::new();
        }
        let high = state.text().line(1).unwrap().text.to_units()[5];
        let low = state.text().line(3).unwrap().text.to_units()[0];
        [high]
            .into_iter()
            .chain(format!(":{n}/{}\0😀", state.text().line_count()).encode_utf16())
            .chain([low])
            .collect()
    });
    let custom = || {
        line_numbers(LineNumberConfig {
            format_number: Some(format.clone()),
        })
    };
    for (name, extension) in [
        (
            "custom-first",
            Extension::group([custom().with_precedence(Precedence::High), custom()]),
        ),
        (
            "default-first",
            Extension::group([custom().with_precedence(Precedence::Low), custom()]),
        ),
        ("removed", Extension::default()),
    ] {
        configured = configured
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(extension)],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        snapshot(&mut output, name, &configured, 1..=4);
    }
    output.push_str("calls");
    for n in &*calls.lock().unwrap() {
        write!(output, "\t{n}").unwrap();
    }
    let other = line_numbers(LineNumberConfig {
        format_number: Some(Arc::new(|n, _| n.to_string().encode_utf16().collect())),
    });
    let conflict = matches!(
        stored(Extension::group([
            custom().with_precedence(Precedence::High),
            other
        ])),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    );
    write!(output, "\nconflict\t{conflict}\n").unwrap();

    let blanks = |n| Text::from_lines(&vec![&[][..]; n]).unwrap();
    let mut sizing = state(&blanks(9), decimal());
    snapshot(&mut output, "width-9", &sizing, 9..=9);
    for (name, count) in [
        ("width-10", 10),
        ("width-down-to-9", 9),
        ("width-99", 99),
        ("width-100", 100),
        ("width-down-to-99", 99),
    ] {
        let length = sizing.text().len();
        let changes = ChangeSet::of(length, [Change::new(0..length, blanks(count))]).unwrap();
        sizing = sizing.update(&changes, None).unwrap().state;
        snapshot(&mut output, name, &sizing, count..=count);
    }
    assert_eq!(output, include_str!("fixtures/utf16_line_numbers.tsv"));
}

#[test]
fn rejects_nonempty_invalid_requests_before_formatting() {
    let installed = state(
        &Text::default(),
        line_numbers(LineNumberConfig {
            format_number: Some(Arc::new(|_, _| {
                panic!("invalid rows must not sample a formatter")
            })),
        }),
    );
    for lines in [0..=0, 0..=1, 1..=2, usize::MAX..=usize::MAX] {
        assert_eq!(
            line_number_projection(&installed, lines),
            Err(EditError::InvalidRange)
        );
    }
    let absent = state(&Text::default(), highlight_active_line_gutter());
    assert_eq!(line_number_projection(&absent, 0..=2), Ok(None));
}
