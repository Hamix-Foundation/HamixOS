use hxheap::Spans;

#[test]
fn adjacent_and_overlapping_spans_join() {
    let mut spans = Spans::new();
    spans.add(10, 20);
    spans.add(30, 40);
    assert!(!spans.covers(10, 40));
    spans.add(20, 30);
    assert!(spans.covers(10, 40));
    spans.add(5, 45);
    assert!(spans.covers(5, 45));
    assert!(!spans.covers(4, 6));
    assert!(!spans.covers(44, 46));
}

#[test]
fn removing_splits_and_reports_what_was_held() {
    let mut spans = Spans::new();
    spans.add(0, 100);
    assert_eq!(spans.remove(40, 60), [(40, 60)]);
    assert!(spans.covers(0, 40) && spans.covers(60, 100));
    assert!(!spans.covers(39, 41) && !spans.covers(59, 61));
    let mut pieces = spans.remove(30, 70);
    pieces.sort_unstable();
    assert_eq!(pieces, [(30, 40), (60, 70)]);
    assert!(spans.remove(30, 70).is_empty());
    assert!(spans.covers(0, 30) && spans.covers(70, 100));
}

#[test]
fn a_huge_reservation_is_one_span() {
    let mut spans = Spans::new();
    spans.add(1, 1 << 40);
    assert!(spans.covers(1, 1 << 40));
    assert_eq!(spans.remove(0, usize::MAX), [(1, 1 << 40)]);
    assert!(!spans.covers(1, 2));
}
