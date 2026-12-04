use super::*;
use crate::tree::json_recovery::pack::{Kind, Packing, Part, Record};

// Captured from the SHA-512-pinned @lezer/common 1.5.7 and @lezer/lr 1.4.13
// using @lezer/json 1.0.3. Assert the full physical shape (including packed
// entries and their end indexes), not only the visible named-node ranges.
const PINNED: &str = include_str!("pinned.tsv");

fn numbers(s: &str) -> impl Iterator<Item = usize> + '_ {
    s.split(['[', ']', ','])
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap())
}

fn shape(part: &Part) -> String {
    fn words(node: &Part, base: usize, data: &mut Vec<usize>) {
        let at = data.len();
        assert!(matches!(node.kind, Kind::Packed(_)));
        data.extend([
            usize::from(node.term().unwrap()),
            node.span.start - base,
            node.span.end - base,
            0,
        ]);
        for child in &node.children {
            words(child, base, data);
        }
        data[at + 3] = data.len();
    }
    if part.kind == Kind::Buffer {
        let mut data = Vec::new();
        for child in &part.children {
            words(child, part.span.start, &mut data);
        }
        return format!("[\"buffer\",{},{data:?}]", part.span.len()).replace(' ', "");
    }
    let positions: Vec<_> = part
        .children
        .iter()
        .map(|p| p.span.start - part.span.start)
        .collect();
    let children: Vec<_> = part.children.iter().map(shape).collect();
    format!(
        "[{},{},null,{positions:?},[{}]]",
        part.term().unwrap(),
        part.span.len(),
        children.join(",")
    )
    .replace(' ', "")
}

fn pack(tree: &SyntaxTree) -> &Packing {
    tree.json_recovery
        .as_ref()
        .unwrap()
        .packing
        .as_ref()
        .unwrap()
}

#[test]
fn runtime_layout_and_cut_cursor_match_pinned_common_and_lr() {
    let parser = Parser::stock_json();
    let doc = seed(&"a".repeat(1500), ",", "}");
    let astral = doc.replacen("aa", "🗺", 1);
    let primary = byte_tree(&parser, &doc);
    let caps = || Work::for_test(PACK_WORK);
    for line in PINNED.lines() {
        let columns: Vec<_> = line.split('\t').collect();
        if columns[0] == "cut" {
            let values = numbers(columns[1]).collect::<Vec<_>>();
            let [from, to, low, high, exact] = values[..] else {
                panic!("bad cut row: {line}");
            };
            let p = pack(&primary);
            let safe = p.open_window(from..to, &caps()).unwrap();
            assert_eq!(safe, low..high, "{line}");
            assert_eq!(
                p.direct_at(73, &safe, &caps())
                    .is_some_and(|part| part.kind == Kind::Target),
                exact == 1,
                "{line}"
            );
            continue;
        }
        let [case, len, target, words, expected_shape, direct] = columns[..] else {
            panic!("bad packing row: {line}");
        };
        let len = len.parse().unwrap();
        let target: usize = target.parse().unwrap();
        let flat = numbers(words).collect::<Vec<_>>();
        let (rows, remainder) = flat.as_chunks::<4>();
        assert!(remainder.is_empty());
        let records = || {
            rows.iter()
                .map(|r| Record {
                    term: r[0] as u16,
                    span: r[1]..r[2],
                    size: r[3] / 4,
                })
                .collect::<Vec<_>>()
        };
        let at = flat[target * 4 + 1];
        let same = |p: &Packing| {
            assert_eq!(shape(&p.root), expected_shape, "{case}");
            assert_eq!(
                p.direct_at(at, &(0..len), &caps())
                    .is_some_and(|part| part.kind == Kind::Target),
                direct == "true",
                "{case}"
            );
        };
        if case == "primary" || case == "astral" {
            let doc = if case == "primary" { &doc } else { &astral };
            let raw: Vec<_> = doc.encode_utf16().collect();
            for tree in [
                byte_tree(&parser, doc),
                parser.parse_json_units(&raw, false).unwrap(),
            ] {
                let p = pack(&tree);
                let actual: Vec<_> = p
                    .records
                    .iter()
                    .flat_map(|r| [usize::from(r.term), r.span.start, r.span.end, r.size * 4])
                    .collect();
                assert_eq!(actual, flat, "{case}");
                assert_eq!(p.records.len(), 29);
                same(p);
            }
        } else {
            // Compare the same packer on the pinned winning controls, even
            // when capture intentionally did not publish a reusable proof.
            let p = Packing::build(records(), len, target, &caps()).unwrap();
            same(&p);
            let doc = match case {
                "packed-509" => seed(&"a".repeat(500), ",", "}"),
                "direct-1009" => seed(&"a".repeat(1000), ",", "}"),
                "packed-1009" => format!(
                    "[0,20,21,{{\"m\":\"{}\",}},22,23,{}0]",
                    "a".repeat(1000),
                    " ".repeat(2440),
                ),
                "direct-1025" => seed(&"a".repeat(1016), ",", "}"),
                _ => panic!("unknown pin case {case}"),
            };
            let units: Vec<_> = doc.encode_utf16().collect();
            for tree in [
                byte_tree(&parser, &doc),
                parser.parse_json_units(&units, false).unwrap(),
            ] {
                if direct == "true" {
                    let p = pack(&tree);
                    same(p);
                    if case == "direct-1009" {
                        for (gap, expected, exact) in [
                            (2..len - 2, 27..1152, true),
                            (8..len - 2, 74..1152, false),
                            (2..1083, 27..1058, false),
                        ] {
                            let safe = p.open_window(gap, &caps()).unwrap();
                            assert_eq!(safe, expected);
                            assert_eq!(
                                p.direct_at(at, &safe, &caps())
                                    .is_some_and(|part| part.kind == Kind::Target),
                                exact,
                            );
                        }
                    }
                } else {
                    assert!(tree.json_recovery.is_none(), "{case}");
                }
            }
        }
    }
}

#[test]
fn projection_declines_unsupported_layouts_even_with_a_read_proof() {
    let parser = Parser::stock_json();
    let doc = seed(&"a".repeat(1500), ",", "}");
    let fits = byte_tree(&parser, &doc);
    let projection = pack(&fits);
    let limited = Work::for_test(5);
    assert!(projection.open_window(2..4093, &limited).is_none());
    assert!(limited.try_spend(1));

    // Even one source pass cannot fit the packing allowance.
    let large = format!("{doc}{}", " ".repeat(PACK_WORK + 1 - doc.len()));
    let many = format!("{},{}0]", &doc[..1652], "0,".repeat(80));
    let deep = doc.replacen(
        "0,20",
        &format!("{}0{},20", "[".repeat(30), "]".repeat(30)),
        1,
    );
    // Six or more distant repeat groups need real balancing, not just
    // wrappers with unit weight. This stays within the work and record limits.
    let balanced = format!(
        "{},{}0]",
        &doc[..1582],
        format!("{}0,", " ".repeat(1024)).repeat(6)
    );
    for input in [large, many, deep, balanced] {
        let tree = byte_tree(&parser, &input);
        assert!(
            tree.json_recovery
                .as_ref()
                .expect("keeps the read proof")
                .packing
                .is_none(),
            "input length {}",
            input.len()
        );
        assert_eq!(tree.reused_subtrees(), 0);
    }
}
