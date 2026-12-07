// Replay an adjacent tail edit from a completed worker and a cold worker.
// The first stage ends on a stored line break after the published prefix.
macro_rules! replay_worker_prefix {
    ($worker:ty, $previous:expr, $edited:expr, $expected:expr) => {{
        let previous = $previous;
        let edited = $edited;
        let units = previous.text().to_units();
        let covered = syntax(previous).parsed_to();
        let cut = covered
            + units[covered..]
                .iter()
                .position(|&unit| unit == 10)
                .unwrap();
        let mut worker = <$worker>::default();
        let (saved, prefix) = worker.ensure(previous, cut, usize::MAX).unwrap();
        assert_eq!(prefix.unwrap().parsed_to(), cut);
        assert!(saved > 0);
        let old = worker
            .ensure(previous, units.len(), usize::MAX)
            .unwrap()
            .1
            .unwrap();
        assert!(old.complete());

        let end = edited.text().len();
        let (cold, fresh) = <$worker>::default()
            .ensure(edited, end, usize::MAX)
            .unwrap();
        // A cold worker cannot publish EOF in this many rounds.
        let quota = cold - saved;
        let (used, ready) = worker.ensure(edited, end, quota).unwrap();
        assert_eq!(used, quota);
        let ready = ready.expect("completed stylesheet prefix must save live rounds");
        assert_eq!(fingerprint(ready.tree()), $expected);
        assert_eq!(fingerprint(fresh.unwrap().tree()), $expected);
        assert!(!syntax(edited).complete());
        let published = worker.force(edited, end, 0).unwrap().unwrap();
        assert!(syntax(&published.state).complete());
        assert_eq!(fingerprint(syntax(&published.state).tree()), $expected);
    }};
}
