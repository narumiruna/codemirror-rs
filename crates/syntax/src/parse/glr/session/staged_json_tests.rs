use std::sync::LazyLock;

use super::{
    super::{cold_json_fixture as fixture, cold_tape::STAGED_ROWS},
    *,
};
use crate::{parse::Work, tree::cold};

static PARSER: LazyLock<Parser> = LazyLock::new(Parser::stock_json);

fn input(name: &str) -> (Vec<u16>, usize) {
    let mut units = fixture::input(name);
    let cut = units.len() - 1;
    units.extend([32, 32]);
    (units, cut)
}

fn native(units: Vec<u16>, strict: bool) -> RecoveringSession {
    let mut session = RecoveringSession::new_json_units(&PARSER, units, strict);
    session.start_json_tape = false;
    session
}

fn rows(tree: &SyntaxTree) -> Vec<Vec<usize>> {
    let mut rows = Vec::new();
    fixture::named(tree.root(), |row| rows.push(row.to_vec()));
    rows
}

fn hash(rows: &[Vec<usize>]) -> u32 {
    let mut hash = 2_166_136_261;
    fixture::hash(&mut hash, rows.iter().flatten().copied());
    hash
}

fn assert_pinned_complete_rows(key: &str, output: &[Vec<usize>]) {
    let row = fixture::rows().find(|row| row[0] == key).unwrap();
    assert_eq!(output.len(), row[2].parse::<usize>().unwrap(), "{key}");
    assert_eq!(format!("{:08x}", hash(output)), row[3], "{key}");
}

fn stage(session: &mut RecoveringSession, cut: usize, rounds: usize) -> SyntaxTree {
    let (tree, complete) = session.advance(cut, rounds).unwrap().output.unwrap();
    assert!(!complete);
    tree
}

fn finish(session: &mut RecoveringSession, len: usize) -> (Vec<Vec<usize>>, usize) {
    let step = session.advance(len, 10_000).unwrap();
    let (tree, complete) = step.output.unwrap();
    assert!(complete);
    (rows(&tree), step.output_work)
}

fn compare_pin(emit: bool) {
    for name in ["array-2503-1021", "wrap-word-65536", "long-gap-after"] {
        let (units, cut) = input(name);
        for strict in [false, true] {
            let mut job = RecoveringSession::new_json_units(&PARSER, units.clone(), strict);
            STAGED_ROWS.set(Some(Vec::new()));
            let tree = stage(&mut job, cut, 10_000);
            let tape = STAGED_ROWS.take().unwrap();
            let end = cut + 1;
            assert_eq!(tree.root().range(), 0..end);
            assert_eq!(tree.reuse_stats(), crate::ReuseStats::default());
            assert!(!tree.has_json_recovery_candidate());
            let named = rows(&tree);
            let mut layout = Vec::new();
            let (projection, _, _) =
                cold::probe(&PARSER, &tape, end, &Work::for_test(10_000_000), |row| {
                    layout.push(row.to_vec())
                });
            let quads: Vec<_> = tape
                .iter()
                .map(|r| {
                    vec![
                        r.id,
                        r.start,
                        r.end,
                        if r.size == 0 {
                            usize::MAX - 3
                        } else {
                            r.size * 4
                        },
                    ]
                })
                .collect();
            let baseline = rows(&stage(&mut native(units.clone(), strict), cut, 10_000));
            if fixture::needs_native(name) {
                assert!(projection.is_none(), "{name}");
                assert_eq!(named, baseline);
            } else {
                assert_eq!(rows(&projection.unwrap()), named);
                assert_eq!((named.len(), hash(&named)), (7510, 4_085_086_618));
                assert_eq!((quads.len(), hash(&quads)), (7510, 1_420_364_618));
                assert_eq!((baseline.len(), hash(&baseline)), (7511, 773_127_882));
            }
            if emit {
                let key = format!("{name}-{}", usize::from(strict));
                println!("prefix\t{key}\t{cut}\t{end}\t{}", units.len());
                let prefix: String = units[..end]
                    .iter()
                    .map(|unit| format!("{unit:04x}"))
                    .collect();
                println!("input\t{key}\t{prefix}");
                for (kind, rows) in [
                    ("tape", &quads),
                    ("layout", &layout),
                    ("named", &named),
                    ("baseline", &baseline),
                ] {
                    for row in rows {
                        let row = row
                            .iter()
                            .map(|&n| {
                                if n == usize::MAX - 3 {
                                    "-4".to_owned()
                                } else {
                                    n.to_string()
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(",");
                        println!("row\t{key}\t{kind}\t{row}");
                    }
                }
            }
        }
    }
}

#[test]
fn staged_packing_matches_pinned_rows_or_preserves_native_geometry() {
    compare_pin(false);
}

#[test]
#[ignore = "offline ordered row replay with the SHA-512-verified parser"]
fn staged_exact_rows() {
    compare_pin(true);
}

#[test]
fn staged_packing_is_repeatable_and_exhaustion_is_atomic() {
    let (units, cut) = input("array-2503-1021");
    let len = units.len();
    for strict in [false, true] {
        let new_job = || RecoveringSession::new_json_units(&PARSER, units.clone(), strict);
        let mut job = new_job();
        // The previous cut needs a synthetic error to finish. Its named
        // rows stay native even though the live tape can still be used later.
        STAGED_ROWS.set(Some(Vec::new()));
        let before = stage(&mut job, cut - 1, 10_000);
        assert!(STAGED_ROWS.take().unwrap().is_empty());
        assert_eq!(
            rows(&before),
            rows(&stage(&mut native(units.clone(), strict), cut - 1, 10_000))
        );
        let first = job.advance(cut, 1).unwrap();
        assert_eq!(first.rounds, 1);
        let (snapshot, false) = first.output.unwrap() else {
            panic!("staged snapshot")
        };
        let frontier = job.frontier().unwrap();
        let live = |job: &RecoveringSession| {
            let parse = job.live.as_ref().unwrap();
            let tape = &parse.json_tape().unwrap().records;
            let reads = parse.tokens.reads.as_ref().unwrap().get();
            (
                parse.tree.node_count(),
                tape.len(),
                tape.capacity(),
                reads.end,
                reads.eof,
            )
        };
        let private = live(&job);
        assert!(job.prefix.is_none());
        let saved = std::mem::replace(
            &mut job.live.as_mut().unwrap().work,
            Work::for_test(first.output_work - 1),
        );
        let short = job.frontier();
        assert!(
            matches!(job.advance(cut, 0), Err(ParseError::LimitExceeded { offset }) if offset == cut + 1)
        );
        assert_eq!(job.frontier(), short);
        assert_eq!(live(&job), private);
        assert!(job.prefix.is_none());
        job.live.as_mut().unwrap().work = Work::for_test(first.output_work);
        let retry = job.advance(cut, 0).unwrap();
        assert_eq!((retry.rounds, retry.output_work), (0, first.output_work));
        assert_eq!(rows(&retry.output.unwrap().0), rows(&snapshot));
        assert_eq!(live(&job), private);
        job.live.as_mut().unwrap().work = saved;
        assert_eq!(job.frontier(), Some(frontier));

        // The same reached boundary without any stage closure leaves the
        // same finalization and the same live Work balance.
        let mut control = new_job();
        let _ = control.advance(cut, 1).unwrap();
        let parse = control.live.as_mut().unwrap();
        while parse.cursor.byte <= cut {
            assert!(parse.round().unwrap().is_none());
        }
        assert_eq!(control.frontier(), Some(frontier));
        assert_eq!(finish(&mut control, len), finish(&mut job, len));
        assert_eq!(hash(&rows(&snapshot)), 4_085_086_618);
        assert_eq!(before.root().range(), 0..cut);
        let cap = GlrMode::stock_json(strict)
            .work_budget(&PARSER, len)
            .remaining();
        let mut baseline = native(units.clone(), strict);
        let native_stage = baseline.advance(cut, 10_000).unwrap();
        let native_live = cap - baseline.frontier().unwrap().2;
        println!(
            "stage-work\tstrict={strict}\tcut={cut}\tend={}\tcap={cap}\tnative-live={native_live}\tnative-stage={}\tlive={}\tstage={}\tleft={}",
            frontier.0,
            native_stage.output_work,
            cap - frontier.2,
            first.output_work,
            frontier.2 - first.output_work
        );
    }
}

#[test]
fn live_rebind_keeps_the_tape_but_recovery_does_not() {
    let (mut units, cut) = input("array-2503-1021");
    let mut warm = RecoveringSession::new_json_units(&PARSER, units.clone(), true);
    let packed = stage(&mut warm, cut, 10_000);
    let unchanged = units.len() - 1;
    units.push(32);
    assert!(warm.rebind_unread_unit_tail(units.clone(), unchanged));
    let resumed = stage(&mut warm, cut, 0);
    assert_eq!(rows(&resumed), rows(&packed));
    let (tree, _) = finish(&mut warm, units.len());
    assert_pinned_complete_rows("rebound-live-eof", &tree);
    assert_eq!(hash(&rows(&packed)), 4_085_086_618);

    let units = fixture::input("astral-error");
    let mut recovered = RecoveringSession::new_json_units(&PARSER, units.clone(), false);
    let old = stage(&mut native(units, false), 5, 100);
    let repaired = stage(&mut recovered, 5, 100);
    assert!(recovered.live.as_ref().unwrap().cold_tape.is_none());
    assert_eq!(rows(&old), rows(&repaired));
}

#[test]
fn completed_prefix_retains_the_verified_tape() {
    let edited = fixture::input("rebound-checkpoint-eof");
    let units = &edited[..edited.len() - 1];
    for strict in [false, true] {
        let mut job = RecoveringSession::new_json_units(&PARSER, units.to_vec(), strict);
        let original = stage(&mut job, 1, 100);
        let _ = finish(&mut job, units.len());
        assert_eq!(job.completed_prefix(), Some(1));
        assert!(job.rebind_unread_unit_tail(edited.clone(), units.len() - 1));
        assert_eq!(rows(&stage(&mut job, 1, 0)), rows(&original));
        let (output, _) = finish(&mut job, edited.len());
        assert_pinned_complete_rows("rebound-checkpoint-eof", &output);
    }
}
