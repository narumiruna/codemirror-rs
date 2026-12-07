use std::{cell::RefCell, convert::Infallible};

use codemirror_language::{ParseJob, ParseRequest, ParseService, ParseSkip, ParseStep};
use codemirror_state::Text;
use serde_json::{Value, json};

struct Job<'a> {
    calls: usize,
    trace: &'a RefCell<Vec<&'static str>>,
}

impl ParseJob for Job<'_> {
    type Tree = ();
    type Error = Infallible;

    fn advance(&mut self, request: ParseRequest<'_, ()>) -> Result<ParseStep<()>, Self::Error> {
        self.trace.borrow_mut().push("advance");
        self.calls += 1;
        Ok(if self.calls < 4 {
            ParseStep::Pending
        } else {
            ParseStep::Publish {
                tree: (),
                parsed_to: request.text.len(),
                skipped: vec![ParseSkip::UntilVisible(5..10)],
            }
        })
    }

    fn restart(&mut self) {}
}

#[test]
fn yields_after_incomplete_work_and_wakes_inside_a_skipped_range() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/parse_service_slice.json")).unwrap();
    let trace = RefCell::default();
    let mut service = ParseService::new(
        Text::new("abcdefghijkl"),
        Job {
            calls: 0,
            trace: &trace,
        },
    );
    service.set_viewport(0..4).unwrap();
    assert!(!service.work_until(0, || panic!("read-only")).unwrap());
    for (i, budget) in [1, 2, 1, 1].into_iter().enumerate() {
        let mut checks = 0;
        let ready = service
            .work_until(usize::MAX, || {
                trace.borrow_mut().push("check");
                checks += 1;
                checks == budget
            })
            .unwrap();
        assert_eq!(
            json!({"ready": ready, "trace": trace.take()}),
            pin["slices"][i]
        );
    }
    assert_eq!(
        json!(service.syntax_tree().unwrap().parsed_to()),
        pin["skippedTreeEnd"]
    );
    let wakes = [5, 10, 8, 8].map(|at| service.set_viewport(at..at).unwrap());
    assert_eq!(json!(wakes), pin["wakes"]);
    assert_eq!(service.dirty_ranges(), std::slice::from_ref(&(5..10)));
}

#[test]
fn frozen_clock_does_not_disable_the_step_limit() {
    let trace = RefCell::default();
    let mut service = ParseService::new(
        Text::new("abcdefghijkl"),
        Job {
            calls: 0,
            trace: &trace,
        },
    );
    service.set_viewport(0..4).unwrap();
    assert!(!service.work_until(3, || false).unwrap());
    assert_eq!(trace.take(), ["advance"; 3]);
    assert!(service.work_until(1, || panic!("already done")).unwrap());
}
