use codemirror_rs::{
    EditorState, Extension, Text,
    language::{
        HighlightLayer, HighlightProperties, HighlightTag, html::html_language, lezer::style_tags,
    },
    language_data::{NativeLanguage, html_with_base, json_extension, json_language},
    merge::*,
    theme_one_dark::{ONE_DARK_HIGHLIGHT_STYLE, highlight_layer, one_dark_highlighting},
    utf16,
};

fn color(run: &DeletionWidgetRun) -> u32 {
    run.syntax.foreground.map_or(0, |color| color.rgba32() >> 8)
}

fn units(source: &str) -> utf16::Text {
    utf16::Text::from_units(&source.encode_utf16().collect::<Vec<_>>()).unwrap()
}

fn unit_state(
    original: utf16::Text,
    draft: &str,
    extensions: utf16::Extension,
) -> utf16::EditorState {
    utf16::EditorState::new_with_extensions(
        utf16::TextInput::Text(&units(draft)),
        utf16::EditorSelection::single(0, 0),
        utf16::Extension::group([
            unified_merge_view_utf16(original, Default::default()),
            extensions,
        ]),
    )
    .unwrap()
}

#[test]
fn pinned_languages_layers_and_unit_budget() {
    let json = json_language();
    let configured =
        json.with_node_props(&[
            style_tags([("String", vec![HighlightTag::new("number")])]).unwrap()
        ]);
    let fallback = HighlightLayer::Fallback(ONE_DARK_HIGHLIGHT_STYLE);
    let scoped = HighlightLayer::Active(
        ONE_DARK_HIGHLIGHT_STYLE.with_language_scope(NativeLanguage::Json.highlight_id()),
    );
    let limit = format!("\"{}x\"", "😀".repeat(1498));
    for expected in include_str!("fixtures/merge_deletion_syntax.tsv").lines() {
        let name = expected.split('\t').next().unwrap();
        let text = match name {
            "3000 units" => limit.clone(),
            "3001 units" => format!("{limit} "),
            "mounted script" => "<script>const v = 31</script>".into(),
            _ => "\"value\"".into(),
        };
        let (a, b) = match name {
            "configured first" => (
                Extension::group([configured.extension(), json.extension()]),
                utf16::Extension::group([
                    configured.viewport_extension_utf16(),
                    json.utf16_extension(),
                ]),
            ),
            "stock first" => (
                Extension::group([json.extension(), configured.extension()]),
                utf16::Extension::group([json.utf16_extension(), configured.utf16_extension()]),
            ),
            "mounted script" => (
                html_with_base(Default::default()),
                html_language().with_stock_mounts().utf16_extension(),
            ),
            "no language" => (Extension::default(), utf16::Extension::default()),
            _ => (
                json.viewport_extension().unwrap(),
                json.viewport_extension_utf16(),
            ),
        };
        let (layer, unit_layer) = match name {
            "fallback only" => (
                highlight_layer(fallback),
                utf16::theme_one_dark::highlight_layer(fallback),
            ),
            "scoped suppresses fallback" => (
                Extension::group([highlight_layer(scoped), highlight_layer(fallback)]),
                utf16::Extension::group([
                    utf16::theme_one_dark::highlight_layer(scoped),
                    utf16::theme_one_dark::highlight_layer(fallback),
                ]),
            ),
            _ => (
                one_dark_highlighting(),
                utf16::theme_one_dark::one_dark_highlighting(),
            ),
        };
        let offset = if name == "mounted script" { 10 } else { 1 };
        let check = |lines: &[DeletionWidgetLine]| {
            let run = lines[0]
                .runs
                .iter()
                .find(|r| r.range.contains(&offset))
                .unwrap();
            assert_eq!(
                format!(
                    "{name}\t{}\t{:06x}\t{}",
                    lines.len(),
                    color(run),
                    u8::from(run.changed)
                ),
                expected
            );
        };
        if name != "unpaired unit" {
            let state = EditorState::with_extensions(
                "null",
                Extension::group([
                    unified_merge_view(UnifiedMergeConfig::new(Text::new(&text))),
                    a,
                    layer,
                ]),
            )
            .unwrap();
            check(
                &unified_merge_deletion_widget(&state, 0, &Default::default())
                    .unwrap()
                    .unwrap()
                    .lines,
            );
        }
        let original = if name == "unpaired unit" {
            utf16::Text::from_lines(&[&[34, 0xd800, 34]]).unwrap()
        } else {
            units(&text)
        };
        let state = unit_state(original, "null", utf16::Extension::group([b, unit_layer]));
        check(
            &unified_merge_deletion_widget_utf16(&state, 0, &mut Default::default())
                .unwrap()
                .unwrap()
                .lines,
        );
    }
}

#[test]
fn mounted_body_keeps_creation_highlighter_and_rebuilds_with_current_state() {
    let mut lines: Vec<_> = (0..260).map(|i| format!("common line {i}")).collect();
    lines[180] = "\"value\"".into();
    let original = units(&lines.join("\n"));
    lines[180] = "null".into();
    let slot = utf16::Compartment::new();
    let mut s = unit_state(
        original,
        &lines.join("\n"),
        utf16::Extension::group([
            json_language().viewport_extension_utf16(),
            slot.of(utf16::theme_one_dark::one_dark_highlighting()),
        ]),
    );
    let mut hosts = Utf16DeletionHosts::default();
    let mut previous = None;
    let mut show = |s: &utf16::EditorState, range: std::ops::Range<usize>| {
        hosts
            .update(s, range, |item, _| {
                mounted_deletion_lines_utf16(&item.widget).unwrap()
            })
            .unwrap()
    };
    assert!(show(&s, 0..1).is_empty());
    let apply = |s: &utf16::EditorState, e| {
        s.prepare_transaction(&[utf16::TransactionSpec {
            effects: &[e],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state
    };
    s = apply(&s, slot.reconfigure(utf16::Extension::default()));
    for name in ["syntax-captured", "syntax-remount", "syntax-rebuilt"] {
        if name == "syntax-remount" {
            assert!(show(&s, 0..1).is_empty());
        }
        if name == "syntax-rebuilt" {
            let m = unified_merge_state_utf16(&s).unwrap().unwrap();
            let ch = utf16::ChangeSet::of(
                m.original().len(),
                [utf16::Change::new(
                    m.original().line(181).unwrap().range,
                    units("\"fresh\""),
                )],
            )
            .unwrap();
            s = apply(&s, original_doc_change_effect_utf16(&s, ch).unwrap());
        }
        let (item, node) = show(&s, s.text().line(181).unwrap().range).pop().unwrap();
        let first = &node[0];
        let rgb = color(&first.runs[0]);
        let actual = format!(
            "{name}\t{}\trgb({}, {}, {})\t{}",
            String::from_utf16(
                &item
                    .widget
                    .original
                    .slice_units(first.range.clone(), &[10])
                    .unwrap()
            )
            .unwrap(),
            rgb >> 16,
            (rgb >> 8) & 255,
            rgb & 255,
            previous
                .as_ref()
                .is_some_and(|old| std::rc::Rc::ptr_eq(old, &node))
        );
        assert_eq!(
            actual,
            include_str!("../../merge/tests/fixtures/live_merge.tsv")
                .lines()
                .find(|line| line.split('\t').next() == Some(name))
                .unwrap()
        );
        previous = Some(node);
    }
}

const ORIGINAL: &str = "{\n\"alpha\": 12345,\n\"shared\": false\n}";

#[test]
fn recorded_breaks_and_limit_override_map_styles_to_original_bytes() {
    let src = "header 😀\r\n[\r\n  \"é\",\r\n\r\n  123\r\n]\r\ntail";
    let state = |limit| {
        EditorState::with_extensions(
            "header 😀\r\nnull\r\ntail",
            Extension::group([
                unified_merge_view(UnifiedMergeConfig::new(Text::new(src))),
                json_extension(),
                one_dark_highlighting(),
                DeletionWidgetConfig {
                    syntax_highlight_deletions_max_length: limit,
                    ..Default::default()
                }
                .extension(),
            ]),
        )
        .unwrap()
    };
    let plan = |limit| {
        unified_merge_deletion_widget(&state(limit), 0, &Default::default())
            .unwrap()
            .unwrap()
    };
    let limit = "[\n  \"é\",\n\n  123\n]\n".encode_utf16().count();
    let on = plan(limit);
    assert_eq!(on.at, "header 😀\r\n".len());
    assert_eq!(on.lines.len(), 5);
    assert!(on.lines[2].range.is_empty());
    assert!(on.lines[2].runs.is_empty());
    let number = on.lines[3]
        .runs
        .iter()
        .find(|r| color(r) == 0xe5c07b)
        .unwrap();
    assert_eq!(&src[number.range.clone()], "123");
    assert!(number.changed);
    let off = plan(limit - 1);
    assert!(
        off.lines
            .iter()
            .flat_map(|l| &l.runs)
            .all(|r| r.syntax == HighlightProperties::EMPTY)
    );
}

#[test]
fn gap_stays_plain_when_expanded_even_with_high_length_limit() {
    let original = Text::new("0\n".repeat(2002));
    let state = EditorState::with_extensions(
        "null",
        Extension::group([
            unified_merge_view(UnifiedMergeConfig::new(original)),
            json_extension(),
            one_dark_highlighting(),
            DeletionWidgetConfig {
                syntax_highlight_deletions_max_length: usize::MAX,
                ..Default::default()
            }
            .extension(),
        ]),
    )
    .unwrap();
    let mut deletions = UnifiedMergeDeletionState::default();
    let plan = |deletions: &_| {
        unified_merge_deletion_widget(&state, 0, deletions)
            .unwrap()
            .unwrap()
    };
    let closed = plan(&deletions);
    assert_eq!(closed.gap.unwrap().index, 1000);
    let merge = unified_merge_state(&state).unwrap().unwrap();
    assert!(deletions.expand(&state, &merge.chunks()[0]).unwrap());
    let open = plan(&deletions);
    assert!(open.gap.is_none());
    assert!(open.lines.len() > closed.lines.len());
    for line in closed.lines.iter().chain(&open.lines) {
        assert!(
            line.runs
                .iter()
                .all(|r| r.changed && r.syntax == HighlightProperties::EMPTY)
        );
    }
}

#[test]
fn hidden_blocks_and_absent_merges_do_not_parse() {
    let strict = json_language().configure(Some(true), None);
    let draft = "\"long enough clean UTF-8 value\"";
    let merged = |config: DeletionWidgetConfig| {
        EditorState::with_extensions(
            draft,
            Extension::group([
                unified_merge_view(UnifiedMergeConfig::new(Text::new(
                    "\"long enough clean UTF-8 value!",
                ))),
                strict.extension(),
                one_dark_highlighting(),
                config.extension(),
            ]),
        )
        .unwrap()
    };
    let plan = |state: &_| unified_merge_deletion_widget(state, 0, &Default::default());
    assert!(plan(&EditorState::new("no merge")).unwrap().is_none());
    assert!(
        plan(&merged(Default::default())).is_err(),
        "strict slice parse error"
    );
    let inline = merged(DeletionWidgetConfig {
        allow_inline_diffs: true,
        ..Default::default()
    });
    assert!(plan(&inline).unwrap().unwrap().lines.is_empty());
    assert!(
        plan(&merged(DeletionWidgetConfig {
            syntax_highlight_deletions: false,
            ..Default::default()
        }))
        .unwrap()
        .is_some()
    );
}

#[test]
fn independent_unit_parse_installs_only_the_winning_parser() {
    let field = utf16::StateField::new(
        |state| {
            assert_eq!(
                state.text(),
                &units("null"),
                "user field ran on the deletion"
            );
            Ok(())
        },
        |_, _| Ok(()),
    );
    for (limit, highlighted) in [(3, true), (2, false)] {
        let state = unit_state(
            units("42"),
            "null",
            utf16::Extension::group([
                (&field).into(),
                json_language().viewport_extension_utf16(),
                utf16::theme_one_dark::one_dark_highlighting(),
                DeletionWidgetConfig {
                    syntax_highlight_deletions_max_length: limit,
                    highlight_changes: false,
                    ..Default::default()
                }
                .extension_utf16(),
            ]),
        );
        let widget = unified_merge_deletion_widget_utf16(&state, 0, &mut Default::default())
            .unwrap()
            .unwrap();
        let run = &widget.lines[0].runs[0];
        assert!(!run.changed);
        assert_eq!(color(run) != 0, highlighted);
    }
}

#[test]
fn configured_markdown_and_tracked_parser_follow_install_order() {
    use codemirror_rs::language::{
        TextDecoration,
        markdown::{MarkdownDialect, MarkdownParserConfig, markdown_with_parser},
    };
    let markdown = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            base: MarkdownDialect::Extended,
            ..Default::default()
        },
    );
    for (first, second, strike) in [
        (markdown.clone(), json_extension(), true),
        (json_extension(), markdown, false),
    ] {
        let state = EditorState::with_extensions(
            "null",
            Extension::group([
                unified_merge_view(UnifiedMergeConfig::new(Text::new("~~value~~"))),
                first,
                second,
                one_dark_highlighting(),
            ]),
        )
        .unwrap();
        let widget = unified_merge_deletion_widget(&state, 0, &Default::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            widget.lines[0].runs.iter().any(|run| run.range.contains(&4)
                && run.syntax.text_decoration == Some(TextDecoration::LineThrough)),
            strike
        );
    }
}

#[test]
fn pinned_deletion_runs() {
    let draft = ORIGINAL.replace("alpha", "beta").replace("12345", "67890");
    let oracle = include_str!("../host-probes/x11/browser-deletion.txt");
    for phase in ["initial", "no-changes", "no-syntax", "no-layer"] {
        let config = DeletionWidgetConfig {
            highlight_changes: phase != "no-changes",
            syntax_highlight_deletions: phase != "no-syntax",
            ..Default::default()
        };
        let original = Text::new(ORIGINAL);
        let state = EditorState::with_extensions(
            &draft,
            Extension::group([
                unified_merge_view(UnifiedMergeConfig::new(original.clone())),
                json_extension(),
                if phase == "no-layer" {
                    Extension::default()
                } else {
                    one_dark_highlighting()
                },
                config.extension(),
            ]),
        )
        .unwrap();
        let block = unified_merge_deletion_widget(&state, 0, &Default::default())
            .unwrap()
            .unwrap();
        let line = &block.lines[0];
        let runs = line
            .runs
            .iter()
            .map(|run| {
                format!(
                    "{}..{}:#{:06x}:{}",
                    run.range.start - line.range.start,
                    run.range.end - line.range.start,
                    run.syntax.foreground.map_or(0, |color| color.rgba32() >> 8),
                    u8::from(run.changed)
                )
            })
            .collect::<Vec<_>>()
            .join("|");
        let text = original.slice(line.range.clone()).unwrap();
        let row = format!("deletion={phase} text={text} runs={runs}");
        assert_eq!(
            row,
            oracle
                .lines()
                .find(|r| r.starts_with(&format!("deletion={phase} ")))
                .unwrap()
        );
    }
}
