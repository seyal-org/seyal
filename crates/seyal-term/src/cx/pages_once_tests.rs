//! A switch pressed again before the answer asks nothing more.

use super::*;

fn count(app: &App, name: &str) -> usize {
    let all = sent(app).into_iter().chain(launched(app));
    all.filter(|(n, _)| n == name).count()
}

#[test]
fn a_switch_pressed_twice_opens_once() {
    // `h1` is connected, `h2` is not: its sign-in is asked once too.
    for (host, rule, asked) in [("h1", "r2", "forward.open"), ("h2", "r1", "host.connect")] {
        let mut app = app();
        let _ = page(&mut app, Page::Forwards);
        for _ in 0..2 {
            turn_on(&mut app, host, rule);
        }
        assert_eq!(count(&app, asked), 1, "{host}");
    }
}
