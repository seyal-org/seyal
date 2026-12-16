use super::*;
use seyal_core::runtime::Runtime;

#[test]
fn every_status_has_a_distinct_non_colour_cue() {
    let all = [
        Status::Working,
        Status::AwaitingInput,
        Status::Approval,
        Status::Background(None),
        Status::Succeeded,
        Status::Failed,
        Status::Idle,
    ];
    let glyphs: Vec<_> = all.iter().map(|s| status_glyph(*s)).collect();
    for (i, a) in glyphs.iter().enumerate() {
        for b in &glyphs[i + 1..] {
            assert_ne!(a, b);
        }
    }
    assert_eq!(status_glyph(Status::Approval), Some("!"));
    assert_eq!(status_glyph(Status::AwaitingInput), Some("?"));
    assert_eq!(status_glyph(Status::Background(Some(2))), Some("\u{2026}"));
    // Running is a solid disc, not a glyph.
    assert_eq!(status_glyph(Status::Running), None);
    // Working and Running differ by shape: only Running fills the ring.
    let fills = |status| {
        let mut scene = UiScene::default();
        let colors = crate::app::appearance::Appearance::default().colors(true, false);
        status_chip(&mut scene, [0.0, 0.0, 20.0, 13.0], status, 10.0, colors);
        // The first shape is the ring: filled for Running, hollow for Working.
        scene.shapes()[0].fill
    };
    assert_ne!(fills(Status::Working), fills(Status::Running));
}

#[test]
fn background_waiting_is_muted_not_amber_and_names_its_count_until_it_is_narrow() {
    let colors = crate::app::appearance::Appearance::default().colors(true, false);
    assert_ne!(
        colors.status_color(Status::Background(None)),
        colors.status_color(Status::Approval)
    );
    assert_eq!(
        colors.status_color(Status::Background(None)),
        colors.status_color(Status::Idle)
    );
    assert_eq!(
        colors.status_color(Status::Approval),
        colors.status_color(Status::AwaitingInput)
    );
    let words = |width, status| {
        let mut scene = UiScene::default();
        status_chip(&mut scene, [0.0, 0.0, width, 13.0], status, 10.0, colors);
        scene
            .texts()
            .iter()
            .map(|t| t.text.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        words(200.0, Status::Background(Some(2))),
        ["Waiting on background (2)"]
    );
    assert_eq!(
        words(200.0, Status::Background(None)),
        ["Waiting on background"]
    );
    assert_eq!(words(200.0, Status::Approval), ["!", "Awaiting approval"]);
    assert_eq!(words(200.0, Status::AwaitingInput), ["?", "Needs input"]);
    // Narrow: the word goes, and the ring with its three dots still says it.
    assert!(words(24.0, Status::Background(Some(2))).is_empty());
    let mut scene = UiScene::default();
    status_chip(
        &mut scene,
        [0.0, 0.0, 24.0, 13.0],
        Status::Background(Some(2)),
        10.0,
        colors,
    );
    assert_eq!(scene.shapes().len(), 4);
}

#[test]
fn the_chip_fits_small_rows_and_drops_the_word_before_the_mark() {
    let colors = crate::app::appearance::Appearance::default().colors(true, false);
    let mut scene = UiScene::default();
    let narrow = status_chip(
        &mut scene,
        [0.0, 0.0, 20.0, 11.0],
        Status::Failed,
        10.0,
        colors,
    );
    assert!(narrow <= 20.0);
    assert!(!scene.texts().iter().any(|t| t.text == "Failed"));
    let mut wide = UiScene::default();
    status_chip(
        &mut wide,
        [0.0, 0.0, 120.0, 13.0],
        Status::Failed,
        10.0,
        colors,
    );
    assert!(wide.texts().iter().any(|t| t.text == "Failed"));
    // A wide but short row keeps the ring and glyph and drops the clipped word.
    let mut short = UiScene::default();
    status_chip(
        &mut short,
        [0.0, 0.0, 120.0, 11.0],
        Status::Failed,
        10.0,
        colors,
    );
    assert!(!short.texts().iter().any(|t| t.text == "Failed"));
}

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
