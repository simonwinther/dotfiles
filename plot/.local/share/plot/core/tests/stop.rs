//! Work that is no longer wanted ends at once, without an effect on other work.
use plot_core::{
    program::Stop,
    sheet::{Line, evaluate},
};
use std::{thread, time::Duration, time::Instant};

fn run(text: &str) -> Vec<Line> {
    evaluate(&[text.into()], [(-5.0, 5.0); 3], false)
}

#[test]
fn stopping_ends_sums_within_sums() {
    let stop = Stop::default();
    let own = stop.clone();
    let work = thread::spawn(move || {
        own.listen();
        run("sum(sum(sum(i j k, i, 1, 9000), j, 1, 9000), k, 1, 9000)")
    });
    thread::sleep(Duration::from_millis(60));
    assert!(!work.is_finished());
    stop.raise();
    let start = Instant::now();
    work.join().unwrap();
    assert!(start.elapsed().as_millis() < 200, "{:?}", start.elapsed());
    assert_eq!(run("sum(k, k, 1, 100000)")[0].number, Some(5_000_050_000.0));
}
