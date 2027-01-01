//! Tab strip labels, sizing and scrolling.

use serde_json::Value;

pub(crate) const TAB_GAP: f32 = 2.0;
/// A capsule never gets narrower than this (tile, a readable name, room for its status); past
/// that the strip scrolls. The active capsule also keeps room for its close button.
pub(crate) const TAB_MIN_WIDTH: f32 = 108.0;
pub(crate) const TAB_MIN_ACTIVE: f32 = 132.0;
const TAB_MAX_WIDTH: f32 = 240.0;
pub(crate) const CLOSE_SIZE: f32 = 18.0;

pub(super) fn is_generic(name: &str) -> bool {
    let name = name.trim();
    matches!(name, "" | "~")
        || name.eq_ignore_ascii_case("tab")
        || name.eq_ignore_ascii_case("terminal")
        || name.eq_ignore_ascii_case("shell")
}

/// The path as a person writes it: `~` and `~/rel` under the home directory (however the
/// platform spells it: see [`super::place`]), otherwise as given.
pub(super) fn tilde_path(path: &str) -> String {
    super::place::tilde(path, super::place::homes())
}

/// The last path component, or `Home` / the root for a home or root directory.
pub(super) fn cwd_name(cwd: &str) -> String {
    super::place::folder_name(cwd, super::place::homes())
}

/// The folder a tab or pane is named after: the project root Core reported when it holds the
/// working directory (a stale or untrusted answer that does not is ignored), else the
/// working directory itself.
pub(super) fn naming_dir<'a>(project: Option<&'a str>, cwd: Option<&'a str>) -> Option<&'a str> {
    match (project, cwd) {
        (Some(project), Some(cwd)) if super::place::is_within(project, cwd) => Some(project),
        (_, cwd) => cwd,
    }
}

pub(super) fn collect(node: &Value, out: &mut Vec<String>) {
    if let Some(pane) = node["pane"].as_str() {
        out.push(pane.to_owned());
    } else if node["type"] == "split" {
        collect(&node["a"], out);
        collect(&node["b"], out);
    }
}

/// Automatic names follow workspace order. Explicit names stay with the tab when it moves.
#[cfg(test)]
pub(crate) fn tab_title(tab: &Value, index: usize) -> String {
    tab_title_in(tab, index, None)
}

/// The title with the focused pane's folder known. A tab nobody renamed (Core leaves out
/// `name_is_custom` then) shows that folder's name; a renamed tab keeps its name; with no
/// folder known the automatic name is `Terminal N`.
#[cfg(test)]
pub(crate) fn tab_title_in(tab: &Value, index: usize, directory: Option<&str>) -> String {
    title_with_pane(tab, index, directory, None)
}

pub(super) fn title_with_pane(
    tab: &Value,
    index: usize,
    directory: Option<&str>,
    lead: Option<&super::panels::PaneRow>,
) -> String {
    if tab["name_is_custom"] != true
        && let Some(row) = lead
    {
        if let Some(title) = &row.agent_title {
            return crate::app::text_safe::clean(title);
        }
        if let Some(title) = tab_destination(row) {
            return crate::app::text_safe::clean(&title);
        }
    }
    let named = tab["name"]
        .as_str()
        .filter(|name| tab["name_is_custom"] == true || !is_generic(name));
    let auto = tab["name_is_custom"] != true;
    let folder = directory.filter(|d| auto && !d.trim().is_empty());
    match (folder, named) {
        (Some(path), _) => crate::app::text_safe::clean(&cwd_name(path)),
        (None, Some(name)) => crate::app::text_safe::clean(name),
        (None, None) => format!("Terminal {}", index + 1),
    }
}

/// Use reported locations. A restored shell's historical route is not its current destination.
fn tab_destination(row: &super::panels::PaneRow) -> Option<String> {
    if let Some(context) = &row.kube {
        return Some(context.as_ref().map_or_else(
            || super::connections::UNKNOWN_LOCATION.into(),
            |place| place.context.clone(),
        ));
    }
    if let Some(host) = &row.host {
        return Some(
            row.saved_host
                .as_ref()
                .map_or(host, |saved| &saved.label)
                .clone(),
        );
    }
    if row.endpoint_unknown {
        return Some(super::connections::UNKNOWN_LOCATION.into());
    }
    row.identity
        .typed
        .as_deref()
        .map(|hint| format!("{hint} (likely)"))
}

/// Fit capsule widths in `room`, including gaps. With spare room, grow the narrowest capsules
/// first, up to the maximum width. When space is tight, shrink the widest ones first, down to
/// each capsule's minimum. When even the minimums do not fit, the strip scrolls.
pub(crate) fn fit_widths(natural: &[f32], mins: &[f32], room: f32) -> Vec<f32> {
    let gaps = TAB_GAP * natural.len().saturating_sub(1) as f32;
    let want: Vec<f32> = natural
        .iter()
        .zip(mins)
        .map(|(n, m)| n.clamp(*m, TAB_MAX_WIDTH.max(*m)))
        .collect();
    let grow = want.iter().sum::<f32>() + gaps <= room;
    let widths_at = |limit: f32| {
        want.iter().zip(mins).map(move |(&preferred, &minimum)| {
            if grow {
                preferred.max(limit)
            } else {
                preferred.min(limit).max(minimum)
            }
        })
    };
    let total_at = |limit| widths_at(limit).sum::<f32>() + gaps;
    let (mut lo, mut hi) = (0.0_f32, TAB_MAX_WIDTH);
    if total_at(hi) <= room {
        return widths_at(hi).collect();
    }
    if total_at(lo) >= room {
        return widths_at(lo).collect();
    }
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        if total_at(mid) <= room {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    widths_at(lo).collect()
}

/// The scroll of the title-bar strip: an offset in points that glides to its target. A new
/// target starts from the offset drawn at that moment, so it never jumps. Without motion it
/// snaps. At rest it asks for no frames.
#[derive(Clone, Debug, Default)]
pub(crate) struct StripScroll {
    from: f32,
    target: f32,
    started: Option<std::time::Instant>,
    /// When the offset last changed, so the selection lens can stay on its capsule meanwhile.
    touched: Option<std::time::Instant>,
    /// The tab that was last brought into view, how many tabs there were and how wide the strip
    /// was: when any of them changes the active tab is brought into view again.
    followed: Option<(String, usize, i32)>,
}

/// How long after a wheel event the strip counts as still being scrolled.
const SCROLL_SETTLE: std::time::Duration = std::time::Duration::from_millis(90);

pub(crate) const STRIP_GLIDE: std::time::Duration = std::time::Duration::from_millis(220);

impl StripScroll {
    /// The offset to draw at `now`.
    pub(crate) fn offset(&self, now: std::time::Instant) -> f32 {
        let Some(started) = self.started else {
            return self.target;
        };
        let t = now.saturating_duration_since(started).as_secs_f32() / STRIP_GLIDE.as_secs_f32();
        if t >= 1.0 {
            return self.target;
        }
        self.from + (self.target - self.from) * super::motion::Curve::EASE_OUT.at(t)
    }

    /// The offset the strip is heading for.
    pub(crate) fn target(&self) -> f32 {
        self.target
    }

    /// Glide to `target` (or jump, without `motion`).
    pub(crate) fn go_to(&mut self, target: f32, now: std::time::Instant, motion: bool) {
        let target = if target.is_finite() {
            target.max(0.0)
        } else {
            0.0
        };
        if (target - self.target).abs() < 0.01 {
            return;
        }
        self.from = self.offset(now);
        self.target = target;
        self.started = motion.then_some(now);
        self.touched = Some(now);
    }

    /// Move to `target` at once, as a trackpad does under the fingers.
    pub(crate) fn jump_to(&mut self, target: f32, now: std::time::Instant) {
        self.from = target.max(0.0);
        self.target = self.from;
        self.started = None;
        self.touched = Some(now);
    }

    /// True while the strip is being scrolled (a glide, or a wheel event just now).
    pub(crate) fn scrolling(&self, now: std::time::Instant) -> bool {
        self.moving(now)
            || self
                .touched
                .is_some_and(|at| now.saturating_duration_since(at) < SCROLL_SETTLE)
    }

    /// True while the glide runs: the scene must be rebuilt for each frame.
    pub(crate) fn moving(&self, now: std::time::Instant) -> bool {
        self.started
            .is_some_and(|started| now.saturating_duration_since(started) < STRIP_GLIDE)
    }

    /// Whether the active tab is to be brought into view: it, the tab count or the strip's
    /// width differ from the last time. Remembers them.
    pub(crate) fn follow_due(&mut self, tab: &str, count: usize, view: f32) -> bool {
        let key = (tab.to_owned(), count, view.round() as i32);
        if self.followed.as_ref() == Some(&key) {
            return false;
        }
        self.followed = Some(key);
        true
    }
}

/// The offset that brings the capsule `[start, start + width)` into a strip `view` wide, moving
/// `current` no further than needed and leaving `margin` clear on the side it came from.
pub(crate) fn reveal_offset(current: f32, start: f32, width: f32, view: f32, margin: f32) -> f32 {
    if start - margin < current {
        start - margin
    } else if start + width + margin > current + view {
        start + width + margin - view
    } else {
        current
    }
    .max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbered_tabs_keep_explicit_names_even_when_they_look_generic() {
        assert_eq!(tab_title(&json!({"name":"~"}), 0), "Terminal 1");
        assert_eq!(tab_title(&json!({"name":"tab"}), 1), "Terminal 2");
        assert_eq!(tab_title(&json!({"name":"Terminal"}), 2), "Terminal 3");
        assert_eq!(tab_title(&json!({"name":"Build"}), 3), "Build");
        assert_eq!(
            tab_title(&json!({"name":"Shell","name_is_custom":true}), 1),
            "Shell"
        );
    }

    #[test]
    fn an_unrenamed_tab_shows_its_folder_and_a_renamed_one_keeps_its_name() {
        let auto = json!({"name":"~","name_is_custom":false});
        assert_eq!(tab_title_in(&auto, 0, Some("/work/api/")), "api");
        assert_eq!(tab_title_in(&auto, 0, None), "Terminal 1");
        let named = json!({"name":"Build","name_is_custom":true});
        assert_eq!(tab_title_in(&named, 0, Some("/work/api")), "Build");
        // Without a folder an unrenamed tab keeps the name it has.
        assert_eq!(tab_title_in(&json!({"name":"Build"}), 0, None), "Build");
    }

    fn mins(n: usize, active: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                if i == active {
                    TAB_MIN_ACTIVE
                } else {
                    TAB_MIN_WIDTH
                }
            })
            .collect()
    }

    #[test]
    fn capsules_share_the_room_shrink_with_the_count_and_hold_at_their_minimum() {
        let room = 600.0;
        let mut last = f32::MAX;
        for count in 2..=12 {
            let widths = fit_widths(&vec![150.0; count], &mins(count, 0), room);
            let total: f32 = widths.iter().sum::<f32>() + TAB_GAP * (count - 1) as f32;
            let inactive = widths[1];
            assert!(
                inactive <= last + 0.01,
                "{count}: never wider with more tabs"
            );
            last = inactive;
            assert!(
                widths
                    .iter()
                    .zip(mins(count, 0))
                    .all(|(w, m)| *w >= m - 0.01)
            );
            if count == 2 {
                assert_eq!(
                    widths,
                    vec![TAB_MAX_WIDTH; count],
                    "with plenty of room tabs grow to the maximum"
                );
            } else if mins(count, 0).iter().sum::<f32>() + TAB_GAP * (count - 1) as f32 <= room {
                assert!(
                    (total - room).abs() < 0.5,
                    "{count} tabs fill the room: {total}"
                );
            } else {
                // Past the minimum the strip scrolls: the minimums are what is laid out.
                assert_eq!(widths, mins(count, 0));
            }
        }
        assert_eq!(last, TAB_MIN_WIDTH, "twelve tabs are at the minimum");
    }

    #[test]
    fn spare_room_grows_short_capsules_first() {
        assert_eq!(
            fit_widths(&[110.0, 108.0, 200.0], &mins(3, 0), 504.0),
            [150.0, 150.0, 200.0],
        );
    }

    #[test]
    fn a_short_capsule_keeps_its_width_while_the_long_ones_give_way() {
        let widths = fit_widths(&[110.0, 200.0, 200.0], &mins(3, 0), 420.0);
        assert_eq!(widths[1], widths[2]);
        assert!(widths[1] < 200.0 && widths[1] > TAB_MIN_WIDTH);
        assert!(widths[0] >= TAB_MIN_ACTIVE);
    }

    #[test]
    fn the_selected_tab_is_brought_into_view_with_the_least_movement() {
        // Already inside: no movement.
        assert_eq!(reveal_offset(100.0, 150.0, 110.0, 400.0, 14.0), 100.0);
        // Hidden to the right: its right edge (and margin) lines up with the strip's.
        assert_eq!(reveal_offset(0.0, 600.0, 110.0, 400.0, 14.0), 324.0);
        // Hidden to the left: its left edge (and margin) does.
        assert_eq!(reveal_offset(500.0, 120.0, 110.0, 400.0, 14.0), 106.0);
        // Never before the start.
        assert_eq!(reveal_offset(50.0, 4.0, 110.0, 400.0, 14.0), 0.0);
    }

    #[test]
    fn the_strip_glides_then_rests_and_snaps_without_motion() {
        let t0 = std::time::Instant::now();
        let mut scroll = StripScroll::default();
        assert!(!scroll.moving(t0), "idle draws no frames");
        scroll.go_to(300.0, t0, true);
        assert!(scroll.moving(t0));
        let mid = scroll.offset(t0 + STRIP_GLIDE / 2);
        assert!(mid > 150.0 && mid < 300.0, "ease-out: {mid}");
        // A new target mid-flight starts from where it is drawn.
        let now = t0 + STRIP_GLIDE / 4;
        let drawn = scroll.offset(now);
        scroll.go_to(0.0, now, true);
        assert_eq!(scroll.offset(now), drawn);
        let end = now + STRIP_GLIDE;
        assert_eq!(scroll.offset(end), 0.0);
        assert!(!scroll.moving(end), "at rest again");
        // Reduced motion: it is there at once and never asks for a frame.
        let mut still = StripScroll::default();
        still.go_to(300.0, t0, false);
        assert_eq!(still.offset(t0), 300.0);
        assert!(!still.moving(t0));
    }

    #[test]
    fn the_active_tab_is_followed_once_per_change_of_tab_count_or_width() {
        let mut scroll = StripScroll::default();
        assert!(scroll.follow_due("t1", 5, 400.0));
        assert!(
            !scroll.follow_due("t1", 5, 400.0),
            "a wheel scroll is left alone"
        );
        assert!(scroll.follow_due("t2", 5, 400.0));
        assert!(scroll.follow_due("t2", 6, 400.0));
        assert!(scroll.follow_due("t2", 6, 380.0));
    }

    #[test]
    fn a_tab_is_named_after_its_project_only_when_the_project_holds_its_folder() {
        let named = json!({"name":"~","name_is_custom":false});
        let project = Some("/home/ana/code/system-setup");
        let cwd = Some("/home/ana/code/system-setup/docs");
        assert_eq!(
            tab_title_in(&named, 0, naming_dir(project, cwd)),
            "system-setup"
        );
        assert_eq!(tab_title_in(&named, 0, naming_dir(None, cwd)), "docs");
        // A stale answer (the shell has left that project) is ignored.
        assert_eq!(
            tab_title_in(&named, 0, naming_dir(project, Some("/home/ana/notes"))),
            "notes"
        );
        // A look-alike sibling is not inside it.
        assert_eq!(
            tab_title_in(
                &named,
                0,
                naming_dir(project, Some("/home/ana/code/system-setup-old"))
            ),
            "system-setup-old"
        );
        // Windows-style paths follow the same rule.
        assert_eq!(
            tab_title_in(
                &named,
                0,
                naming_dir(Some("C:\\Dev\\App"), Some("c:\\dev\\app\\src\\ui"))
            ),
            "App"
        );
        // An explicit rename always wins.
        let renamed = json!({"name":"build","name_is_custom":true});
        assert_eq!(tab_title_in(&renamed, 0, naming_dir(project, cwd)), "build");
    }
}

#[cfg(test)]
#[test]
fn p10_automatic_tabs_use_agent_and_route_metadata_without_overriding_a_name() {
    use serde_json::json;
    let rows = super::panels::pane_rows(&json!({"rows":[
        {"pane":"a", "agent_title":"Add refund endpoint", "cwd":"/work/api"},
        {"pane":"b", "kube":{"context":"staging","namespace":"web"}, "cwd":"/"},
        {"pane":"c", "host":"ops@orders.example", "cwd":"/"},
        {"pane":"d", "saved_host":{"id":"prod","label":"Old host"}, "cwd":"/work/api"},
        {"pane":"e", "endpoint":"unknown", "identity":{"typed":{"destination":"reported-host"}}}
    ]}));
    assert_eq!(rows.len(), 5);
    let auto = json!({});
    let custom = json!({"name":"My tab","name_is_custom":true});
    for (row, expected) in rows.iter().zip([
        "Add refund endpoint",
        "staging",
        "ops@orders.example",
        "api",
        "Location unknown",
    ]) {
        assert_eq!(
            title_with_pane(&auto, 0, Some("/work/api"), Some(row)),
            expected
        );
        assert_eq!(
            title_with_pane(&custom, 0, Some("/work/api"), Some(row)),
            "My tab"
        );
    }
}
