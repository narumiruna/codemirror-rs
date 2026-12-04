use codemirror_rs::{
    language::lezer::{ParseError, SyntaxTree},
    language_data::json_language,
    utf16::{Change, ChangeSet, Text},
};
use serde_json::{Value, json};

fn read_text(lists: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lists.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn tree_rows(tree: &SyntaxTree) -> Value {
    let mut pending = vec![tree.root()];
    let mut rows = Vec::new();
    while let Some(node) = pending.pop() {
        let range = node.range();
        rows.push(json!([node.name(), range.start, range.end]));
        pending.extend(node.children().rev());
    }
    json!({"rows": rows})
}

fn error_row(error: ParseError) -> Value {
    let mut actual = Value::Null;
    error.map_offset(|value| {
        actual = json!({"error": value});
        value
    });
    actual
}

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/json_utf16_resume.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn bounded_json_unit_stages_match_each_pinned_stop() {
    for row in fixtures().filter(|row| row["kind"] == "stages") {
        let text = read_text(&row["lines"]);
        let strict = row["strict"].as_bool().unwrap();
        let language = json_language().configure(Some(strict), None);
        let mut resumed = language.parse_job_utf16(&text);
        for (at, expected) in row["stages"].as_array().unwrap().iter().enumerate() {
            let mut direct = language.parse_job_utf16(&text);
            let cold = direct.advance(at, 4096);
            let cold = match cold {
                Err(error) => error_row(error),
                Ok(step) => tree_rows(&step.output.unwrap().tree),
            };
            assert_eq!(
                &cold, expected,
                "{} strict={strict} cold at {at}",
                row["name"]
            );
            loop {
                match resumed.advance(at, 1) {
                    Ok(step) => {
                        assert!(step.rounds <= 1);
                        let Some(output) = step.output else { continue };
                        assert_eq!(output.parsed_to, at);
                        assert_eq!(output.complete, at == text.len());
                        assert_eq!(
                            tree_rows(&output.tree),
                            cold,
                            "{} resumed at {at}",
                            row["name"]
                        );
                    }
                    Err(error) => {
                        assert_eq!(error_row(error), cold);
                        break;
                    }
                }
                break;
            }
            if expected.get("error").is_some() {
                // An error at the live frontier ends the job. Additional cold
                // cases get independent jobs below instead of resuming it.
                for (next, later) in row["stages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                    .skip(at + 1)
                {
                    let output = language.parse_job_utf16(&text).advance(next, 4096);
                    assert_eq!(
                        output.map_or_else(error_row, |step| tree_rows(&step.output.unwrap().tree)),
                        *later,
                        "{} strict={strict} cold at {next}",
                        row["name"]
                    );
                }
                break;
            }
        }
    }
}

#[test]
fn tail_rebind_preserves_the_staged_tree_and_validates_the_unit_prefix() {
    let row = fixtures().find(|row| row["kind"] == "edit").unwrap();
    let before = read_text(&row["before"]);
    let after = read_text(&row["after"]);
    let tail = row["tail"].as_u64().unwrap() as usize;
    let stop = row["stop"].as_u64().unwrap() as usize;
    let changes = ChangeSet::of(
        before.len(),
        [Change::new(
            tail..before.len(),
            after.slice(tail..after.len()).unwrap(),
        )],
    )
    .unwrap();
    assert_eq!(changes.apply(&before).unwrap(), after);
    let language = json_language();
    let mut job = language.parse_job_utf16(&before);
    let prefix = job.advance(stop, 4096).unwrap().output.unwrap();
    assert!(!prefix.complete);
    assert_eq!(tree_rows(&prefix.tree), row["prefix"]);

    let observed = ChangeSet::of(before.len(), [Change::new(2..3, Text::default())]).unwrap();
    assert!(!job.rebind_unread_tail(&observed.apply(&before).unwrap(), observed.desc()));
    let false_prefix = ChangeSet::of(
        after.len(),
        [Change::new(2..3, Text::from_lines(&[&[0xdc00]]).unwrap())],
    )
    .unwrap();
    let false_text = false_prefix.apply(&after).unwrap();
    assert!(!job.rebind_unread_tail(&false_text, changes.desc()));
    assert!(job.rebind_unread_tail(&after, changes.desc()));
    let resumed = job.advance(after.len(), 4096).unwrap();
    let cold = language
        .parse_job_utf16(&after)
        .advance(after.len(), 4096)
        .unwrap();
    assert!(resumed.rounds < cold.rounds);
    assert_eq!(tree_rows(&resumed.output.unwrap().tree), row["complete"]);
    assert_eq!(tree_rows(&cold.output.unwrap().tree), row["complete"]);
    assert_eq!(tree_rows(&prefix.tree), row["prefix"]);
}

#[test]
fn completed_json_unit_work_restarts_from_its_verified_prefix() {
    for row in fixtures().filter(|row| row["kind"] == "completed edit") {
        let before = read_text(&row["before"]);
        let after = read_text(&row["after"]);
        let tail = row["tail"].as_u64().unwrap() as usize;
        let stop = row["stop"].as_u64().unwrap() as usize;
        let strict = row["strict"].as_bool().unwrap();
        let language = json_language().configure(Some(strict), None);
        let change = ChangeSet::of(
            before.len(),
            [Change::new(
                tail..before.len(),
                after.slice(tail..after.len()).unwrap(),
            )],
        )
        .unwrap();
        assert_eq!(change.apply(&before).unwrap(), after);
        let mut cold = language.parse_job_utf16(&before);
        let _ = cold.advance(before.len(), 4096).unwrap();
        assert_eq!(cold.completed_prefix(), None);
        assert!(!cold.rebind_unread_tail(&after, change.desc()));

        let mut job = language.parse_job_utf16(&before);
        let stage = job.advance(stop, 4096).unwrap().output.unwrap();
        assert_eq!(
            tree_rows(&stage.tree),
            row["prefix"],
            "stage, strict={strict}"
        );
        let complete = job.advance(before.len(), 4096).unwrap().output.unwrap();
        assert!(complete.complete);
        assert_eq!(tree_rows(&complete.tree), row["original"]);
        assert_eq!(job.completed_prefix(), Some(stop), "strict={strict}");
        let early = ChangeSet::of(
            after.len(),
            [Change::new(3..4, Text::from_lines(&[&[0xdc00]]).unwrap())],
        )
        .unwrap();
        let changed_prefix = early.apply(&after).unwrap();
        assert!(!job.rebind_unread_tail(&changed_prefix, change.desc()));
        assert_eq!(job.completed_prefix(), Some(stop));
        assert!(job.rebind_unread_tail(&after, change.desc()));
        assert_eq!(job.completed_prefix(), None);
        let restored = job.advance(stop, 0).unwrap();
        assert_eq!(restored.rounds, 0);
        assert_eq!(tree_rows(&restored.output.unwrap().tree), row["prefix"]);
        let continued = job.advance(after.len(), 4096).unwrap();
        let cold = language
            .parse_job_utf16(&after)
            .advance(after.len(), 4096)
            .unwrap();
        assert!(continued.rounds < cold.rounds);
        assert_eq!(tree_rows(&continued.output.unwrap().tree), row["complete"]);
        assert_eq!(tree_rows(&cold.output.unwrap().tree), row["complete"]);
        assert_eq!(tree_rows(&complete.tree), row["original"]);
    }
}
