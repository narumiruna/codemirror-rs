use codemirror_rs::{
    Assoc, Compartment, EditorState, Extension, Transaction,
    language::html::{HtmlAttributeSpec, HtmlBase, HtmlCompletionConfig, HtmlTagSpec},
    language_data::{
        ScriptCompletionSource, angular_with_html_base, html_with_base, jinja_with_html_base,
        liquid_with_html_base, vue_with_html_base,
    },
};
use serde_json::{Value, json};

fn extension(mode: &str, alternate: bool) -> Extension {
    let first = String::from(if alternate { "third" } else { "first" });
    let token = [first.as_str(), "second"];
    let attrs = [
        HtmlAttributeSpec::new("role", Some(&["local"])),
        HtmlAttributeSpec::new("2", None),
        HtmlAttributeSpec::new("1", None),
        HtmlAttributeSpec::new("token", Some(&token)),
    ];
    let children: &[&str] = if alternate {
        &["x-alt"]
    } else {
        &["x-inner", "span"]
    };
    let base = HtmlBase::default().with_completion(HtmlCompletionConfig {
        extra_tags: &[
            HtmlTagSpec {
                attributes: &attrs,
                children: Some(children),
                global_attrs: false,
                ..HtmlTagSpec::new("x-box")
            },
            HtmlTagSpec::new("x-inner"),
        ],
        extra_global_attributes: &[
            HtmlAttributeSpec::new("role", Some(&["global"])),
            HtmlAttributeSpec::new("x-global", Some(&["on", "off"])),
        ],
    });
    match mode {
        "html" => html_with_base(base),
        "angular" => angular_with_html_base(base),
        "vue" => vue_with_html_base(base),
        "jinja" => jinja_with_html_base(base),
        "liquid" => liquid_with_html_base(base),
        _ => panic!("unexpected mode {mode}"),
    }
}

fn inspect(state: &EditorState, at: usize, name: &str) -> Value {
    let results: Vec<_> = state
        .language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before)
        .into_iter()
        .map(|source| {
            source(state, at, false).map(|result| {
                let options: Vec<_> = result
                    .options
                    .iter()
                    .filter(|item| {
                        !matches!(name, "global attributes" | "outside custom subtree")
                            || item.label.starts_with("x-")
                    })
                    .map(|item| json!([item.label, item.kind, item.insert]))
                    .collect();
                json!({"from": result.from, "to": result.to.unwrap_or(at), "options": options})
            })
        })
        .collect();
    json!(results)
}

#[test]
fn configured_base_completions_match_the_pin_across_reconfiguration() {
    for line in include_str!("fixtures/html_base_completion.jsonl")
        .lines()
        .skip(1)
    {
        let test: Value = serde_json::from_str(line).unwrap();
        let mode = test["mode"].as_str().unwrap();
        let name = test["name"].as_str().unwrap();
        let at: usize = serde_json::from_value(test["at"].clone()).unwrap();
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            test["doc"].as_str().unwrap(),
            slot.of(extension(mode, false)),
        )
        .unwrap();
        let before = state.clone();
        state
            .update(Transaction::default().with_effects([slot.reconfigure(extension(mode, true))]))
            .unwrap();
        assert_eq!(
            inspect(&state, at, name),
            test["after"],
            "{mode}: {name}: updated"
        );
        assert_eq!(
            inspect(&before, at, name),
            test["before"],
            "{mode}: {name}: retained"
        );
    }
}
