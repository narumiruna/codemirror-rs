//! Replay lint-review/callback-config.mjs. Filter, provider, publication and
//! panel identities follow different rules in the same transaction.
use codemirror_lint::lint::{
    Severity,
    utf16::batch::{
        Action, Diagnostic, MarkerFilter, SET_DIAGNOSTICS_EFFECT, diagnostic_count,
        for_each_diagnostic,
        panel::{auto_panel, get_lint_panel, lint_panel_action_keys},
        providers::{LintSource, force_linting, linter},
        shared_marker_filter,
    },
};
use codemirror_state::utf16::{EditorSelection, EditorState, Extension, TextInput};
use codemirror_view::view::utf16::EditorView;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    task::{Context, Poll, Waker},
    time::Instant,
};

#[test]
fn repeated_sources_do_not_duplicate_a_panel_option_or_merge_distinct_filter_compositions() {
    let mut diagnostic = Diagnostic::new(0..1, Severity::Warning, vec![]);
    diagnostic.actions = ["Fix", "FiX", "😀"]
        .map(|s| Action::with_view(s.encode_utf16().collect(), |_, _| unreachable!()))
        .into();
    let row = Arc::new(diagnostic);
    let calls = Arc::new(AtomicUsize::new(0));
    let source = LintSource::new({
        let row = row.clone();
        let calls = calls.clone();
        move |_| {
            calls.fetch_add(1, SeqCst);
            vec![row.clone()]
        }
    });
    let filters = Arc::new(Mutex::new(String::new()));
    let filter = |c| -> Arc<MarkerFilter> {
        let log = filters.clone();
        Arc::new(move |rows, _| {
            log.lock().unwrap().push(c);
            Ok(rows)
        })
    };
    let (a, b) = (filter('a'), filter('b'));
    let ext = Extension::group([a.clone(), a.clone(), b, a].into_iter().enumerate().map(
        |(i, f)| {
            Extension::group([
                linter(Some(source.clone()), Default::default()),
                shared_marker_filter(f),
                auto_panel(i == 1),
            ])
        },
    ));
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[97]),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap(),
    );
    let (mut batch, jobs) = force_linting(&mut view).unwrap().unwrap();
    assert_eq!(calls.load(SeqCst), 4);
    for (i, mut job) in jobs.into_iter().enumerate() {
        let Poll::Ready(result) = job.as_mut().poll(&mut Context::from_waker(Waker::noop())) else {
            panic!("ready source")
        };
        let publication = batch
            .complete_for(view.state(), i, result, Instant::now())
            .unwrap();
        assert_eq!(publication.is_some(), i == 3);
        if let Some(tr) = publication {
            let list = tr.effects[0].get(&SET_DIAGNOSTICS_EFFECT).unwrap();
            assert_eq!(list.len(), 4);
            assert!(list.iter().all(|d| Arc::ptr_eq(d, &row)));
            view.dispatch(&[tr.as_spec()]).unwrap();
        }
    }
    assert_eq!(filters.lock().unwrap().as_str(), "aba");
    assert_eq!(diagnostic_count(view.state()).unwrap(), 1);
    let mut visits = 0;
    for_each_diagnostic(view.state(), |r, d| {
        assert!(Some(r) == row.unit_range() && Arc::ptr_eq(&d, &row));
        visits += 1;
    })
    .unwrap();
    assert_eq!(visits, 1);
    let [option] = get_lint_panel(&view).unwrap().rows() else {
        panic!("expected a single option")
    };
    let labels: Vec<_> = option
        .actions
        .iter()
        .zip(lint_panel_action_keys(option))
        .map(|(a, key)| {
            let label = a.button_label(key);
            (
                String::from_utf16(&label.accessible_name).unwrap(),
                label.underline,
            )
        })
        .collect();
    assert_eq!(
        labels,
        [
            (" Action: Fix (access key \"F)\".".into(), Some(0)),
            (" Action: FiX (access key \"i)\".".into(), Some(1)),
            (" Action: 😀.".into(), None)
        ]
    );
    assert_eq!(
        String::from_utf16(&row.actions[0].button_label(None).accessible_name).unwrap(),
        " Action: Fix."
    );
}
