use codemirror_autocomplete::{
    CompletionMatcher, MatchMode,
    autocomplete::utf16::{FuzzyMatcher, StrictMatcher},
};

fn units(input: &str) -> Vec<u16> {
    if input == "-" {
        return Vec::new();
    }
    input
        .split(',')
        .flat_map(|run| {
            let (unit, count) = run.split_once('*').unwrap_or((run, "1"));
            std::iter::repeat_n(
                u16::from_str_radix(unit, 16).unwrap(),
                count.parse().unwrap(),
            )
        })
        .collect()
}

fn fields(line: &str) -> [&str; 3] {
    line.split_ascii_whitespace()
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

fn check_fixture(mode: &str) {
    let fixture = include_str!("fixtures/matcher_utf16.txt");
    for group in fixture.split("\n\n").skip(1) {
        let mut lines = group.lines();
        let [kind, name, pattern] = fields(lines.next().unwrap());
        if kind != mode {
            continue;
        }
        let pattern = units(pattern);
        let mut fuzzy = FuzzyMatcher::new(&pattern);
        let strict = StrictMatcher::new(&pattern);
        for (index, line) in lines.enumerate() {
            let [score, ranges, label] = fields(line);
            let label = units(label);
            let actual = if mode == "fuzzy" {
                fuzzy.match_label(&label)
            } else {
                strict.match_label(&label)
            };
            let expected = (score != "none").then(|| {
                let ranges = ranges
                    .split(',')
                    .filter(|&range| range != "-")
                    .map(|range| {
                        let (start, end) = range.split_once(':').unwrap();
                        start.parse::<usize>().unwrap()..end.parse().unwrap()
                    })
                    .collect::<Vec<_>>();
                (score.parse::<i64>().unwrap(), ranges)
            });
            assert_eq!(
                actual.map(|m| (m.score, m.ranges)),
                expected,
                "{kind} {name} row {index}"
            );
        }
    }
}

#[test]
fn fuzzy_matches_pinned_exact_units_in_source_order() {
    check_fixture("fuzzy");
}

#[test]
fn strict_matches_pinned_exact_units() {
    check_fixture("strict");
}

#[test]
fn byte_matcher_keeps_scalar_ranges_and_utf16_scores() {
    let cases = [
        (MatchMode::Fuzzy, "A😀", "a😀", -303, &[[0, 5]][..]),
        (MatchMode::Fuzzy, "A😀", "za😀", -904, &[[1, 6]]),
        (MatchMode::Fuzzy, "𐐨b", "𐐀-Bar", -306, &[[0, 4], [5, 6]]),
        (MatchMode::Fuzzy, "café", "CAFÉTitle", -309, &[[0, 5]]),
        (MatchMode::Strict, "A😀", "a😀", -200, &[[0, 5]]),
        (MatchMode::Strict, "ΟΣ", "οςx", -300, &[[0, 4]]),
    ];
    for (mode, pattern, label, score, ranges) in cases {
        let actual = CompletionMatcher::new(pattern, mode)
            .match_label(label)
            .unwrap();
        let actual_ranges: Vec<_> = actual.ranges.iter().map(|r| [r.start, r.end]).collect();
        assert_eq!((actual.score, actual_ranges.as_slice()), (score, ranges));
    }
    assert!(
        CompletionMatcher::new("aé", MatchMode::Strict)
            .match_label("a😀")
            .is_none()
    );
}
