use std::borrow::Cow;

use super::super::{Glr, GlrMode, Roots, Work, cold_json_fixture as fixture};
use super::{ParseError, Source};
use crate::{Parser, SyntaxTree, tree::json_cold};

fn start<'a>(parser: &'a Parser, units: &'a [u16], strict: bool, cold: bool) -> Glr<'a, 'a> {
    let mut parse = Glr::with_source(
        parser,
        Source::Units(Cow::Borrowed(units)),
        GlrMode::stock_json(strict),
    );
    parse.enable_json_capture();
    if cold {
        parse.enable_cold_json();
    }
    parse
}

fn boundary(parse: &mut Glr<'_, '_>) -> Roots {
    loop {
        if let Some(roots) = parse.round().unwrap() {
            return roots;
        }
    }
}

#[derive(Default)]
struct Rows {
    count: usize,
    hash: Option<u32>,
}

impl Rows {
    fn add(&mut self, row: &[usize]) {
        self.count += 1;
        fixture::hash(self.hash.get_or_insert(2_166_136_261), row.iter().copied());
    }

    fn check(&self, fields: &[&str], label: &str) {
        assert_eq!(self.count, fields[0].parse::<usize>().unwrap(), "{label}");
        assert_eq!(format!("{:08x}", self.hash.unwrap()), fields[1], "{label}");
    }
}

fn dump(name: &str, kind: &str, row: &[usize]) {
    let words = row
        .iter()
        .enumerate()
        .map(|(i, word)| {
            if kind == "tape" && i == 3 && *word == usize::MAX - 3 {
                "-4".to_owned()
            } else {
                word.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    println!("row\t{name}\t{kind}\t{words}");
}

fn named(tree: &SyntaxTree) -> Vec<Vec<usize>> {
    let mut rows = Vec::new();
    fixture::named(tree.root(), |row| rows.push(row.to_vec()));
    rows
}

fn compare_cases(emit: bool) {
    let parser = Parser::stock_json();
    for expected in fixture::rows().filter(|row| row[2] != "error") {
        let name = expected[0];
        let units = fixture::input(name);
        for strict in [true, false] {
            let mut parse = start(&parser, &units, strict, true);
            let cap = parse.work.remaining();
            boundary(&mut parse);
            let left = parse.work.remaining();
            let work = parse.work.clone();
            let mut tape = parse.cold_json.take().expect("ordinary winner");
            tape.close(units.len(), &work).unwrap();
            let close = left - work.remaining();
            let mut recorded = Rows::default();
            for record in &tape.records {
                let size = if record.size == 0 {
                    usize::MAX - 3
                } else {
                    4 * record.size
                };
                let row = [record.id, record.start, record.end, size];
                recorded.add(&row);
                if emit && strict {
                    dump(name, "tape", &row);
                }
            }
            recorded.check(&expected[6..8], name);
            let mut packed = Rows::default();
            let (projected, build, publish) =
                json_cold::probe(&parser, &tape.records, units.len(), &work, |row| {
                    packed.add(row);
                    if emit && strict {
                        dump(name, "layout", row);
                    }
                });
            packed.check(&expected[4..6], name);
            // Compare with a fresh real finish, not just the diagnostic path.
            let mut actual = start(&parser, &units, strict, true);
            let roots = boundary(&mut actual);
            let (tree, finish) = actual.finish(roots).unwrap();
            let mut old = start(&parser, &units, strict, false);
            let old_roots = boundary(&mut old);
            let old_parse = cap - old.work.remaining();
            let (native, native_finish) = old.finish(old_roots).unwrap();
            if fixture::needs_native(name) {
                assert!(projected.is_none(), "{name}");
                assert_eq!(named(&tree), named(&native), "{name}");
            } else {
                let projected = projected.expect(name);
                let rows = named(&tree);
                assert_eq!(rows, named(&projected));
                let mut visible = Rows::default();
                for row in rows {
                    visible.add(&row);
                    if emit && strict {
                        dump(name, "named", &row);
                    }
                }
                visible.check(&expected[2..4], name);
                assert_eq!(finish, close + build + publish);
            }
            println!(
                "work\t{name}\t{strict}\t{}\t{cap}\t{old_parse}\t{native_finish}\t{}\t{close}\t{build}\t{publish}\t{finish}\t{}",
                units.len(),
                cap - left,
                left - finish
            );
        }
    }
}

#[test]
fn cold_json_lr_tapes_and_physical_rows_match_lezer() {
    compare_cases(false);
}

#[test]
#[ignore = "offline row replay; normal test checks pinned digests"]
fn cold_json_exact_row_dump() {
    compare_cases(true);
}

#[test]
fn cold_json_exact_work_limit_includes_publication() {
    let parser = Parser::stock_json();
    for (name, strict) in [("nested-mixed", true), ("wrap-word-65536", false)] {
        let units = fixture::input(name);
        let mut parse = start(&parser, &units, strict, true);
        let cap = parse.work.remaining();
        let roots = boundary(&mut parse);
        let used = cap - parse.work.remaining();
        let (expected, finish) = parse.finish(roots).unwrap();
        let exact = used + finish;
        assert!(exact < cap);
        assert!(finish > 0);
        println!(
            "work-limit\t{name}\tstrict={strict}\tcap={cap}\texact={exact}\tone-short={}\tfinalization={finish}",
            exact - 1
        );
        let mut parse = start(&parser, &units, strict, true);
        parse.work = Work::new(exact);
        assert_eq!(named(&parse.drive().unwrap()), named(&expected));
        let mut parse = start(&parser, &units, strict, true);
        parse.work = Work::new(exact - 1);
        let roots = boundary(&mut parse);
        assert_eq!(parse.work.remaining(), finish - 1);
        assert_eq!(
            parse.finish(roots).unwrap_err(),
            ParseError::LimitExceeded {
                offset: units.len()
            }
        );
    }
}

#[test]
fn cold_json_drops_tape_before_recovery() {
    let parser = Parser::stock_json();
    let units = fixture::input("astral-error");
    let mut parse = start(&parser, &units, false, true);
    let roots = boundary(&mut parse);
    assert!(parse.cold_json.is_none());
    let mut normal = start(&parser, &units, false, false);
    let normal_roots = boundary(&mut normal);
    assert_eq!(
        named(&parse.finish(roots).unwrap().0),
        named(&normal.finish(normal_roots).unwrap().0)
    );
}
