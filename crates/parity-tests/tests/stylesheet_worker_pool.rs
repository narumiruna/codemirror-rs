#[path = "fixtures/stylesheet_handoff.rs"]
mod handoff;

#[test]
fn installed_workers_retain_debt_and_window_end_on_language_replacement() {
    for line in include_str!("../../languages/tests/fixtures/stylesheet_worker_pool.jsonl").lines()
    {
        let pin: serde_json::Value = serde_json::from_str(line).unwrap();
        let mut run = handoff::Handoff::new(pin.clone());
        run.spend();
        run.switch();
        if pin["dialect"] == "json" {
            let mut detached = handoff::Handoff::new(pin);
            detached.spend();
            detached.switch();
            detached.detach_and_install_json();
        }
        for pos in 1..=3 {
            run.credit(pos);
        }
    }
}
