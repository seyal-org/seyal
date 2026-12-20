use super::*;
use seyal_core::runtime::Runtime;

#[test]
fn the_signal_ring_lies_inside_the_card_and_only_for_full_signals() {
    let mut app = App::with_runtime(None, Runtime::new());
    let colors = crate::app::appearance::Appearance::default().colors(true, false);
    let card = [100.0, 50.0, 200.0, 120.0];
    let mut count = |signals: PaneSignals, status: Status| {
        app.appearance.signals = signals;
        let mut scene = UiScene::default();
        signal_halo(&mut scene, &app, card, Some(status), colors);
        scene
            .shapes()
            .into_iter()
            .map(|s| s.rect)
            .collect::<Vec<_>>()
    };
    for signals in [PaneSignals::Classic, PaneSignals::Quiet] {
        assert!(count(signals, Status::Failed).is_empty());
    }
    assert!(count(PaneSignals::Full, Status::Working).is_empty());
    let rects = count(PaneSignals::Full, Status::Failed);
    assert_eq!(rects.len(), 1);
    let [x, y, w, h] = rects[0];
    assert!(x >= card[0] && y >= card[1], "starts inside the card");
    assert!(
        x + w <= card[0] + card[2] && y + h <= card[1] + card[3],
        "ends inside it"
    );
}
