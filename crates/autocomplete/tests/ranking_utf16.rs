use std::{cmp::Ordering, collections::HashMap, ops::Range, ptr};

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionResult, CompletionSection, MatchMode, SectionRank, compare_completions,
    rank_completions_by,
};
use codemirror_state::EditError;

fn units(field: &str) -> Option<Vec<u16>> {
    match field {
        "-" => None,
        "~" => Some(Vec::new()),
        _ => Some(
            field
                .split(',')
                .map(|unit| u16::from_str_radix(unit, 16).unwrap())
                .collect(),
        ),
    }
}

fn ranges(field: &str) -> Vec<Range<usize>> {
    field
        .split(',')
        .filter(|&field| field != "-")
        .map(|field| {
            let (start, end) = field.split_once(':').unwrap();
            start.parse().unwrap()..end.parse().unwrap()
        })
        .collect()
}

struct Candidate {
    text: [Option<Vec<u16>>; 7],
    boost: Option<i32>,
    section: Option<Vec<u16>>,
    rank: SectionRank,
}

impl Candidate {
    fn borrow(&self) -> Completion<'_> {
        let [label, display_label, sort_text, detail, kind, info, insert] =
            self.text.each_ref().map(Option::as_deref);
        Completion {
            label: label.unwrap(),
            display_label,
            sort_text,
            detail,
            kind,
            info,
            info_markdown: false,
            insert,
            apply: None,
            snippet: None,
            commit_characters: None,
            boost: self.boost,
            section: self.section.as_deref().map(|name| CompletionSection {
                name,
                rank: self.rank,
            }),
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
struct Row {
    source: usize,
    index: usize,
    range: Range<usize>,
    score: i64,
    matched: Vec<Range<usize>>,
}

#[test]
fn lossless_ranking_matches_the_pinned_sort_options() {
    let fixture = include_str!("fixtures/ranking_utf16.tsv");
    for case in fixture.split("\n\n").skip(1) {
        let mut lines = case
            .lines()
            .map(|line| line.split('\t').collect::<Vec<_>>());
        let header = lines.next().unwrap();
        let ["case", name, mode, order, doc] = header.as_slice() else {
            panic!("invalid case header: {header:?}");
        };
        let doc = units(doc).unwrap();
        let mode = match *mode {
            "fuzzy" => MatchMode::Fuzzy,
            "strict" => MatchMode::Strict,
            _ => panic!("unknown match mode: {mode}"),
        };
        let mut collation = HashMap::new();
        let mut source_ranges: Vec<Range<usize>> = Vec::new();
        let mut filters = Vec::new();
        let mut candidates: Vec<Vec<Candidate>> = Vec::new();
        let mut expected = Vec::new();
        for fields in lines {
            match fields.as_slice() {
                ["compare", key, order] => {
                    collation.insert(units(key).unwrap(), order.parse::<usize>().unwrap());
                }
                ["source", start, end, filter] => {
                    source_ranges.push(start.parse().unwrap()..end.parse().unwrap());
                    filters.push(filter.parse().unwrap());
                    candidates.push(Vec::new());
                }
                [
                    "option",
                    label,
                    display,
                    sort,
                    detail,
                    kind,
                    info,
                    insert,
                    boost,
                    section,
                    rank,
                ] => {
                    let rank = match *rank {
                        "-" => SectionRank::ByName,
                        "dynamic" => SectionRank::Dynamic,
                        rank => SectionRank::Fixed(rank.parse().unwrap()),
                    };
                    candidates.last_mut().unwrap().push(Candidate {
                        text: [label, display, sort, detail, kind, info, insert]
                            .map(|field| units(field)),
                        boost: (*boost != "-").then(|| boost.parse().unwrap()),
                        section: units(section),
                        rank,
                    });
                }
                ["row", source, index, score, matched] => {
                    let source: usize = source.parse().unwrap();
                    expected.push(Row {
                        source,
                        index: index.parse().unwrap(),
                        range: source_ranges[source].clone(),
                        score: score.parse().unwrap(),
                        matched: ranges(matched),
                    });
                }
                _ => panic!("invalid {name} row: {fields:?}"),
            }
        }
        let borrowed: Vec<Vec<_>> = candidates
            .iter()
            .map(|source| source.iter().map(Candidate::borrow).collect())
            .collect();
        let results: Vec<_> = borrowed
            .iter()
            .zip(source_ranges)
            .zip(filters)
            .map(|((options, range), filter)| CompletionResult {
                range,
                options,
                filter,
            })
            .collect();
        let origins: HashMap<_, _> = results
            .iter()
            .enumerate()
            .flat_map(|(source, result)| {
                result
                    .options
                    .iter()
                    .enumerate()
                    .map(move |(index, option)| (ptr::from_ref(option), (source, index)))
            })
            .collect();
        let ranked = rank_completions_by(&doc, &results, mode, |a, b| match *order {
            "equal" => Ordering::Equal,
            "locale" => {
                let order = compare_completions(a, b);
                assert_eq!(order, collation[a.sort_key()].cmp(&collation[b.sort_key()]));
                order
            }
            "reverse-detail" => b
                .detail
                .unwrap_or_default()
                .cmp(a.detail.unwrap_or_default()),
            _ => panic!("unknown comparison: {order}"),
        })
        .unwrap();
        let actual: Vec<_> = ranked
            .into_iter()
            .map(|row| {
                let (source, index) = origins[&ptr::from_ref(row.completion)];
                Row {
                    source,
                    index,
                    range: row.range,
                    score: row.score,
                    matched: row.match_ranges,
                }
            })
            .collect();
        assert_eq!(actual, expected, "{name}");
    }
}

#[test]
fn only_filtered_results_need_a_document_range_for_matching() {
    let completion = Completion::new(&[0xd800]);
    let mut source = CompletionResult {
        range: 1..2,
        options: &[completion],
        filter: true,
    };
    let rank =
        |source| rank_completions_by(&[], &[source], MatchMode::Strict, |_, _| Ordering::Equal);
    assert_eq!(rank(source.clone()), Err(EditError::InvalidRange));
    source.filter = false;
    let rows = rank(source).unwrap();
    assert_eq!(rows[0].range, 1..2);
    assert!(rows[0].match_ranges.is_empty());
}
