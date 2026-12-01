//! Line indentation from the pinned HTML and template-language mounts.

use codemirror_rs::{
    Text,
    language::{
        IndentOptions, StreamSettings, angular::AngularDocument, html::HtmlDocument,
        jinja::JinjaDocument, liquid::LiquidDocument, php::PhpDocument, vue::VueDocument,
    },
};
use serde_json::Value;

macro_rules! check_indentation {
    ($name:ident, $document:ty) => {
        #[test]
        fn $name() {
            for line in include_str!("fixtures/html_script_indentation.jsonl").lines() {
                let row: Value = serde_json::from_str(line).unwrap();
                let source = row["source"].as_str().unwrap();
                let doc = <$document>::parse(Text::new(source));
                let expected: Vec<(usize, Option<usize>)> =
                    serde_json::from_value(row["indents"].clone()).unwrap();
                let actual: Vec<_> = expected
                    .iter()
                    .map(|&(position, _)| {
                        let columns = doc.indentation(
                            position,
                            StreamSettings::default(),
                            IndentOptions::default(),
                        );
                        (position, columns)
                    })
                    .collect();
                assert_eq!(actual, expected, "{}: (byte, columns)", row["name"]);
            }
        }
    };
}

check_indentation!(html, HtmlDocument);
check_indentation!(angular, AngularDocument);
check_indentation!(vue, VueDocument);
check_indentation!(jinja, JinjaDocument);
check_indentation!(liquid, LiquidDocument);
check_indentation!(php, PhpDocument);
