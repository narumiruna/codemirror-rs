//! Replay the retry lifecycle after a loader fails once it has suspended.
//! A JavaScript async throw is a rejection. A Rust panic still unwinds.

use std::{
    future::{Future, poll_fn},
    panic::{AssertUnwindSafe, catch_unwind},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

use codemirror_rs::language_data::{LANGUAGES, LanguageDescription, NativeAsyncLanguageLoad};
use serde_json::{Value, json};

#[derive(Default)]
struct WakeCount(AtomicUsize);

impl Wake for WakeCount {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

fn poll<F: Future + Unpin>(future: &mut F, waker: &Waker) -> Poll<F::Output> {
    Pin::new(future).poll(&mut Context::from_waker(waker))
}

#[test]
fn retry_after_a_suspended_loader_panics() {
    let oracle: Value =
        serde_json::from_str(include_str!("fixtures/language_data_async_failure.json")).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    for pin in oracle["pins"].as_array().unwrap() {
        let published = manifest["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == pin["name"])
            .unwrap();
        assert_eq!(pin["version"], published["version"]);
        assert_eq!(pin["integrity"], published["integrity"]);
    }

    let description = LanguageDescription::match_filename(LANGUAGES, "data.json").unwrap();
    let calls = AtomicUsize::new(0);
    let released = [AtomicBool::new(false), AtomicBool::new(false)];
    let handle = NativeAsyncLanguageLoad::with_support(description, "initial", |_| {
        let attempt = calls.fetch_add(1, Ordering::Relaxed);
        let release = &released[attempt];
        poll_fn(move |_| {
            if !release.load(Ordering::Relaxed) {
                return Poll::Pending;
            }
            if attempt == 0 {
                panic!("failed after waiting");
            }
            Poll::Ready(Ok::<_, ()>("replacement"))
        })
    });
    let mut steps = oracle["steps"].as_array().unwrap().iter();
    let mut check = |step: &str, facts: Value| {
        let mut actual = json!({
            "step": step,
            "calls": calls.load(Ordering::Relaxed),
            "support": handle.support().as_deref(),
        });
        actual
            .as_object_mut()
            .unwrap()
            .extend(facts.as_object().unwrap().clone());
        assert_eq!(&actual, steps.next().unwrap(), "{step}");
    };

    check("before", json!({}));
    let mut first = handle.load();
    let mut old_waiter = handle.load();
    let wakes = Arc::new(WakeCount::default());
    let old_waker = Waker::from(wakes.clone());
    assert!(poll(&mut first, Waker::noop()).is_pending());
    assert!(poll(&mut old_waiter, &old_waker).is_pending());
    check(
        "pending",
        json!({"joined": first.same_attempt(&old_waiter)}),
    );

    // Drive the failure directly, without a loader wake. The attempt must
    // notify waiters even when the loader panics instead of waking them.
    released[0].store(true, Ordering::Relaxed);
    let failure = catch_unwind(AssertUnwindSafe(|| poll(&mut first, Waker::noop()))).unwrap_err();
    let failed = failure.downcast_ref::<&str>() == Some(&"failed after waiting");
    check("failed", json!({"failed": failed}));
    let mut retry = handle.load();
    let mut new_waiter = handle.load();
    check(
        "retry",
        json!({"newAttempt": !retry.same_attempt(&first), "joined": retry.same_attempt(&new_waiter)}),
    );
    assert_eq!(wakes.0.load(Ordering::Relaxed), 1);
    assert!(poll(&mut retry, Waker::noop()).is_pending());
    let old_failed = catch_unwind(AssertUnwindSafe(|| poll(&mut old_waiter, &old_waker))).is_err();
    check(
        "old waiter",
        json!({"failed": old_failed, "retryKept": handle.load().same_attempt(&retry)}),
    );

    released[1].store(true, Ordering::Relaxed);
    let Poll::Ready(Ok(result)) = poll(&mut retry, Waker::noop()) else {
        panic!("retry did not load support");
    };
    let Poll::Ready(Ok(joined)) = poll(&mut new_waiter, Waker::noop()) else {
        panic!("new waiter did not receive support");
    };
    assert!(Arc::ptr_eq(&handle.support().unwrap(), &result));
    check(
        "loaded",
        json!({"sharedResult": Arc::ptr_eq(&result, &joined), "cached": handle.load().same_attempt(&retry)}),
    );
    assert!(steps.next().is_none());
}
