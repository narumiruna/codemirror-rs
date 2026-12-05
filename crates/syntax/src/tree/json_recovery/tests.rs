use std::sync::LazyLock;

use super::*;
use crate::{STOCK_JSON_GRAMMAR, session::RecoveringSession};

mod packing;
mod revision;

fn seed(text: &str, comma: &str, close: &str) -> String {
    format!(
        "[0,20,21,{}{{\"m\":\"{text}\"{comma}{close}{},22,23,{}0]",
        " ".repeat(64),
        " ".repeat(64),
        " ".repeat(2440),
    )
}

fn byte_tree(parser: &Parser, source: &str) -> SyntaxTree {
    parser
        .parse_incremental_json_recovering(source, &[])
        .unwrap()
}

fn lone_proof(tree: &SyntaxTree) -> &Proof {
    let [proof] = tree
        .json_recovery
        .as_ref()
        .expect("missing winning proof")
        .proofs
        .as_slice()
    else {
        panic!("expected one recovered Object proof");
    };
    proof
}

#[test]
fn stock_json_winning_object_has_a_read_proof() {
    let parser = Parser::stock_json();
    // The 4097-unit warm-edit case in the SHA-512-pinned reference fixture.
    // Its seed is 4095 units. Capture is not gated by the new reuse threshold.
    let source = seed(&"a".repeat(1500), ",", "}");
    assert_eq!(source.len(), 4095);
    let units: Vec<_> = source.encode_utf16().collect();
    let bytes = byte_tree(&parser, &source);
    let exact = parser
        .parse_incremental_json_units(units.clone(), false, &[])
        .unwrap();
    for tree in [&bytes, &exact] {
        let proof = lone_proof(tree);
        assert_eq!(
            (proof.span.clone(), proof.read_end, proof.entry, proof.exit),
            (73..1582, 1583, 18, 4)
        );
        let object = tree.node_record(proof.node).unwrap();
        assert!(
            tree.root()
                .children()
                .next()
                .unwrap()
                .children()
                .any(|node| node.shares_record(object))
        );
        assert_eq!(object.name(), "Object");
        assert_eq!(object.range(), proof.span);
        assert_eq!(
            object
                .children()
                .map(|node| (node.name(), node.range()))
                .collect::<Vec<_>>(),
            [
                ("{", 73..74),
                ("Property", 74..1580),
                (",", 1580..1581),
                ("⚠", 1581..1581),
                ("}", 1581..1582),
            ]
        );
        assert!(Arc::ptr_eq(
            &tree.json_recovery.as_ref().unwrap().config,
            parser.json_recovery_id.as_ref().unwrap()
        ));
        assert_eq!(tree.reused_subtrees(), 0);
    }
    let ReadSource::Bytes(bytes_read) = &lone_proof(&bytes).source else {
        panic!("wrong source kind")
    };
    let ReadSource::Units(units_read) = &lone_proof(&exact).source else {
        panic!("wrong source kind")
    };
    assert_eq!(&**bytes_read, &source[73..1583]);
    assert_eq!(&**units_read, &units[73..1583]);
    assert!(bytes_read.encode_utf16().eq(units_read.iter().copied()));

    for at in [1582, 1583] {
        let mut edited = source.clone();
        edited.replace_range(at..at + 1, "\t");
        let tree = byte_tree(&parser, &edited);
        let ReadSource::Bytes(read) = &lone_proof(&tree).source else {
            panic!("wrong source kind")
        };
        assert_eq!(read == bytes_read, at == 1583);
    }
}

#[test]
fn witness_copies_native_input_without_converting_surrogates() {
    let parser = Parser::stock_json();
    let source = seed(&format!("🗺{}", "a".repeat(1499)), ",", "}");
    let mut units: Vec<_> = source.encode_utf16().collect();
    // The close-brace tokenizer observes this first unit after the Object.
    units[1583] = 0xdc00;
    let bytes = byte_tree(&parser, &source);
    let exact = parser.parse_json_units(&units, false).unwrap();
    assert!(bytes.json_recovery.is_some(), "missing byte proof");
    assert!(exact.json_recovery.is_some(), "missing unit proof");
    let byte = lone_proof(&bytes);
    let unit = lone_proof(&exact);
    assert_eq!((byte.span.clone(), byte.read_end), (73..1585, 1586));
    assert_eq!((unit.span.clone(), unit.read_end), (73..1583, 1584));
    assert!(matches!(&byte.source, ReadSource::Bytes(text) if **text == source[73..1586]));
    assert!(
        matches!(&unit.source, ReadSource::Units(text) if **text == units[73..1584] && text.last() == Some(&0xdc00))
    );
}

#[test]
fn proof_requires_the_stock_configuration_and_whole_synchronous_input() {
    static PARSER: LazyLock<Parser> = LazyLock::new(Parser::stock_json);
    let source = seed(&"a".repeat(1500), ",", "}");
    let units: Vec<_> = source.encode_utf16().collect();
    let tree = byte_tree(&PARSER, &source);
    let separate = Parser::stock_json();
    assert!(!Arc::ptr_eq(
        &tree.json_recovery.as_ref().unwrap().config,
        separate.json_recovery_id.as_ref().unwrap()
    ));

    let changed = separate.with_dynamic_precedence(&[(OBJECT, 1)]).unwrap();
    let foreign = Parser::deserialize(STOCK_JSON_GRAMMAR).unwrap();
    for parser in [&changed, &foreign] {
        assert!(byte_tree(parser, &source).json_recovery.is_none());
        assert!(
            parser
                .parse_json_units(&units, false)
                .unwrap()
                .json_recovery
                .is_none()
        );
    }
    let range = 0..units.len();
    let ranges = std::slice::from_ref(&range);
    assert!(
        PARSER
            .parse_json_unit_ranges(&units, ranges, false)
            .unwrap()
            .json_recovery
            .is_none()
    );

    for mut job in [
        RecoveringSession::new_json(&PARSER, source),
        RecoveringSession::new_json_units(&PARSER, units, false),
    ] {
        let (staged, complete) = job.advance(1650, 10_000).unwrap().output.unwrap();
        assert!(!complete);
        assert!(staged.json_recovery.is_none());
        let (finished, complete) = job.advance(usize::MAX, 10_000).unwrap().output.unwrap();
        assert!(complete);
        assert!(finished.json_recovery.is_none());
    }
}

#[test]
fn proof_rejects_valid_small_eof_and_synthetic_objects() {
    let parser = Parser::stock_json();
    let text = "a".repeat(1500);
    let eof = format!("{{\"m\":\"{text}\",}}");
    let synthetic = format!("[{{\"m\":\"{text}\" ]");
    for input in [
        seed(&text, "", "}"),
        seed(&"a".repeat(1001), "", "}"), // 1009 units, but no repair
        seed(&format!("{}a", "🗺".repeat(499)), ",", "}"), // 1008 units despite large bytes
        seed(&"a".repeat(MAX_READ), ",", "}"),
        eof,
        synthetic,
    ] {
        let tree = byte_tree(&parser, &input);
        assert!(tree.json_recovery.is_none());
        let units: Vec<_> = input.encode_utf16().collect();
        assert!(
            parser
                .parse_json_units(&units, false)
                .unwrap()
                .json_recovery
                .is_none()
        );
    }
}
