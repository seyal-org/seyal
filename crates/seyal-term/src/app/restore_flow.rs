//! The window's side of a restart (#147): the restored strips' clicks and the one-time offer to
//! resume programs, one card per program. See `restore_notice.rs` and `restore_offer.rs`.

use super::*;

#[derive(PartialEq, Eq)]
enum NoticePhase {
    Pending,
    Shown,
    Dismissed,
}

pub(super) struct InterruptionNotice {
    pub(super) boot: String,
    phase: NoticePhase,
}

pub(super) fn acknowledge_interruption(rt: &Backend, boot: &str) {
    let _ = rt.call_background(
        "notice.claim",
        json!({"notice":"service-interruption","expected_boot":boot}),
    );
}

impl App {
    /// A click on a restored pane's strip: Dismiss clears it, the rest of the strip is used up so
    /// the click does not reach the terminal beneath. True when the click was the strip's.
    pub(super) fn restore_notice_click(&mut self) -> bool {
        let point = self.logical_pointer();
        let hit = self.views.iter().find_map(|view| {
            self.restore_notices.kind(&view.session)?;
            let strip = restore_notice::strip_rect(self.geometry().view(view).content)?;
            restore_notice::hits(strip, point).then(|| {
                let dismiss = restore_notice::hits(restore_notice::dismiss_rect(strip), point);
                (view.session.clone(), dismiss)
            })
        });
        let Some((session, dismiss)) = hit else {
            return false;
        };
        if dismiss {
            self.restore_notices.clear(&session);
            self.force_dirty = true;
        }
        true
    }
}

impl App {
    /// A pane's spoken description with what the restored strip says, so it is not colour or
    /// sight only.
    pub(super) fn with_restore_words(
        &self,
        session: &str,
        description: Option<String>,
    ) -> Option<String> {
        let words = self.restore_notices.kind(session).map(|k| k.text());
        match (description, words) {
            (Some(d), Some(w)) => Some(format!("{d}. {w}")),
            (None, Some(w)) => Some(w.to_owned()),
            (d, None) => d,
        }
    }

    /// The area the banner line sits at the bottom of: the workspace, or, when restored panes at
    /// its bottom edge carry strips, only the part above them, so neither covers the other.
    pub(super) fn banner_area(&self, geometry: &scene::Geometry) -> scene::Rect {
        let strips = self.views.iter().filter_map(|view| {
            self.restore_notices.kind(&view.session)?;
            restore_notice::strip_rect(geometry.view(view).content)
        });
        restore_notice::area_above(geometry.workspace, strips)
    }

    pub(super) fn draw_workspace_banner(
        &self,
        scene: &mut gpu::UiScene,
        geometry: &scene::Geometry,
        colors: chrome::ChromeColors,
        banner: Option<&str>,
    ) -> Option<String> {
        let message = banner?;
        chrome::banner(scene, self.banner_area(geometry), colors, message);
        self.service_interruption
            .as_ref()
            .filter(|_| Some(message) == self.restart_banner())
            .map(|notice| notice.boot.clone())
    }

    /// The strips of restored panes, over each pane's bottom edge.
    pub(super) fn draw_restore_strips(
        &self,
        scene: &mut gpu::UiScene,
        geometry: &scene::Geometry,
        colors: chrome::ChromeColors,
    ) {
        for view in &self.views {
            if let Some(kind) = self.restore_notices.kind(&view.session)
                && let Some(strip) = restore_notice::strip_rect(geometry.view(view).content)
            {
                restore_notice::draw(scene, strip, kind, colors);
            }
        }
    }

    pub(super) fn observe_service_interruption(&mut self, boot: Option<&str>) {
        let current = self.service_interruption.as_ref();
        match boot {
            Some(boot) if current.is_none_or(|notice| notice.boot != boot) => {
                self.service_interruption = Some(InterruptionNotice {
                    boot: boot.to_owned(),
                    phase: NoticePhase::Pending,
                });
                self.force_dirty = true;
            }
            None if current.is_some_and(|notice| notice.phase == NoticePhase::Pending) => {
                // Another window may have presented and acknowledged it first.
                self.service_interruption = None;
                self.force_dirty = true;
            }
            _ => {}
        }
    }

    pub(super) fn restart_banner(&self) -> Option<&'static str> {
        self.service_interruption
            .as_ref()
            .filter(|notice| notice.phase != NoticePhase::Dismissed)
            .map(|_| "Background service stopped unexpectedly")
    }

    /// Acknowledge only after the surface presented a frame containing this incident.
    pub(super) fn interruption_presented(&mut self) -> Option<String> {
        let notice = self.service_interruption.as_mut()?;
        if notice.phase == NoticePhase::Pending
            && self.scene_interruption.as_deref() == Some(notice.boot.as_str())
        {
            notice.phase = NoticePhase::Shown;
            Some(notice.boot.clone())
        } else {
            None
        }
    }

    pub(super) fn acknowledge_presented_interruption(&mut self, presented: bool) {
        if presented && let Some(boot) = self.interruption_presented() {
            let rt = self.rt.clone();
            std::thread::spawn(move || acknowledge_interruption(&rt, &boot));
        }
    }

    pub(super) fn presented_interruption(&self) -> Option<&str> {
        self.service_interruption
            .as_ref()
            .filter(|notice| notice.phase != NoticePhase::Pending)
            .map(|notice| notice.boot.as_str())
    }

    pub(super) fn dismiss_restart_banner(&mut self) {
        if let Some(notice) = self.service_interruption.as_mut()
            && notice.phase == NoticePhase::Shown
        {
            notice.phase = NoticePhase::Dismissed;
            self.force_dirty = true;
        }
    }

    /// After a poll: when panes came back with a program that can be resumed, ask once, on its
    /// own card, and only while nothing else is asking. `data` is what the poll read.
    pub(super) fn offer_resume(&mut self, data: &Value) {
        self.prune_resume_offer();
        if self.restore_offered
            || self.restore_offer.is_some()
            || self.overlay != Overlay::None
            || self.confirm.is_some()
            || data["card_enabled"] != true
        {
            return;
        }
        let notices = &self.restore_notices;
        let Some(offer) = restore_offer::build(
            &data["summary"],
            &data["sessions"],
            &data["records"],
            &|s| notices.kind(s) == Some(restore_notice::Kind::AgentUnavailable),
        ) else {
            return;
        };
        self.restore_offered = true;
        self.restore_offer = Some((offer, 0));
        self.show_resume_card();
    }

    /// Takes out of the offer each program whose pane is no longer waiting to be resumed: the
    /// person typed in it (Core dropped the record, in this or another window), or it ended. A
    /// resume card showing for such a program closes and the next one, if any, is shown, so a
    /// window never asks about an offer that has ended. Another question on screen is never
    /// replaced: then only the items go, and the offer is shown again once nothing else is asking.
    /// Reads the strips the last poll updated.
    fn prune_resume_offer(&mut self) {
        let notices = &self.restore_notices;
        let Some((offer, at)) = self.restore_offer.as_mut() else {
            return;
        };
        drop_ended(offer, *at, notices);
        let current = offer.items.get(*at).map(|i| i.session.clone());
        // The session of the resume card the window holds, if it holds one.
        let card = self
            .confirm
            .as_ref()
            .filter(|c| c.action == "resume.run")
            .map(|c| c.params["session"].as_str().unwrap_or_default().to_owned());
        let other_card = self.confirm.is_some() && card.is_none();
        match self.overlay {
            // Its own card is on screen and asks about a program that is no longer offered: ask
            // about the next.
            Overlay::Confirm if card.is_some() && card != current => {
                self.confirm = None;
                self.set_overlay(Overlay::None);
                self.show_resume_card();
            }
            // Nothing is on screen: another question (a card, or the quit dialog over the resume
            // card) took its place and was answered. Ask again about the program still waiting.
            Overlay::None if !other_card => {
                self.confirm = None;
                self.show_resume_card();
            }
            // Its own card is current, or another question is on screen or closing: leave it.
            _ => {}
        }
    }

    fn show_resume_card(&mut self) {
        let card = self
            .restore_offer
            .as_ref()
            .and_then(|(offer, at)| restore_offer::card(offer, *at));
        match card {
            Some(card) => {
                self.confirm = Some(card);
                self.set_overlay(Overlay::Confirm);
                // It appears by itself: a key on its way to the pane answers nothing.
                self.confirm_arrived = Some(Instant::now());
            }
            None => self.restore_offer = None,
        }
        self.force_dirty = true;
    }

    /// A resume card was answered. Resume moves to the next program; Cancel ends the questions.
    pub(super) fn resume_card_answered(&mut self, accepted: bool) {
        let Some((_, at)) = self.restore_offer.as_mut() else {
            return;
        };
        if !accepted {
            self.restore_offer = None;
            return;
        }
        *at += 1;
        // A program the person has since typed in, here or in another window, is not asked about.
        let notices = &self.restore_notices;
        if let Some((offer, at)) = self.restore_offer.as_mut() {
            drop_ended(offer, *at, notices);
        }
        self.show_resume_card();
    }
}

/// Removes the items from `at` on whose pane no longer shows the "can be resumed" strip.
fn drop_ended(offer: &mut restore_offer::Offer, at: usize, notices: &restore_notice::Notices) {
    let mut rest = offer.items.split_off(at.min(offer.items.len()));
    rest.retain(|i| notices.kind(&i.session) == Some(restore_notice::Kind::AgentUnavailable));
    offer.items.extend(rest);
}
