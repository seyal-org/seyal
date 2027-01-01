//! The finished-commands list of each pane, kept off the drawing path (P19).
//!
//! A frame never calls Core for it. Drawing uses the last list that is certain for the screen it
//! draws (same finished count, history, size and marks) and draws nothing otherwise. A refresh
//! is asked of a worker once a pane's screen has stood still for a frame: while a command is
//! printing, the screen changes on every frame and nothing is asked; when it ends, or the view
//! scrolls or reflows, the list is asked for once, the reply wakes the window.

use super::command_results::{CacheKey, Item};
use super::*;
use std::collections::HashMap;
use std::sync::Mutex;

/// One answer from the worker. `items` is `None` when Core could not say.
struct Reply {
    session: String,
    key: CacheKey,
    items: Option<Vec<Item>>,
}

#[derive(Default)]
pub(super) struct Refresh {
    worker: Option<dispatch::Dispatch>,
    inbox: Arc<Mutex<Vec<Reply>>>,
    /// The key each pane's screen had at the previous frame.
    seen: HashMap<String, CacheKey>,
    /// The key of the last request made per pane; a request in flight is in `asking`.
    asked: HashMap<String, CacheKey>,
    asking: std::collections::HashSet<String>,
}

#[cfg(test)]
thread_local! {
    /// Lists this thread asked Core for itself (the window thread must make none while drawing).
    pub(super) static OWN_CALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Asks Core for the list on the calling thread.
fn list_from_core(
    call: impl FnOnce(&str, Value) -> backend::CallResult,
    session: &str,
) -> Option<Vec<Item>> {
    #[cfg(test)]
    OWN_CALLS.with(|n| n.set(n.get() + 1));
    let v = call("session.command_results", json!({"session":session})).ok()?;
    v["items"]
        .as_array()
        .map(|rows| rows.iter().filter_map(Item::parse).collect())
}

impl App {
    /// The list for `screen` if the last answer was for exactly this screen, else empty: nothing
    /// is drawn that is not certain. Makes no call.
    pub(super) fn command_items(&mut self, session: &str, screen: &Screen) -> Vec<Item> {
        let key = super::command_results::cache_key(screen);
        match self.commands.cache.get(session) {
            Some((have, items)) if *have == key => items.clone(),
            _ => Vec::new(),
        }
    }

    /// The list for a person's own key press or prompt jump: asks Core now when the last answer
    /// is not for this screen. Never used by drawing or the pointer.
    pub(super) fn command_items_now(&mut self, session: &str, screen: &Screen) -> Vec<Item> {
        let key = super::command_results::cache_key(screen);
        if let Some((have, items)) = self.commands.cache.get(session)
            && *have == key
        {
            return items.clone();
        }
        let items = list_from_core(|m, p| self.rt.call(m, p), session).unwrap_or_default();
        self.commands_store(session, key, items.clone());
        items
    }

    fn commands_store(&mut self, session: &str, key: CacheKey, items: Vec<Item>) {
        if self.commands.cache.len() > 64 {
            self.commands.cache.clear();
        }
        self.commands.cache.insert(session.to_owned(), (key, items));
    }

    /// Once per frame, before anything is drawn: takes in the worker's answers and asks for a
    /// list for each visible pane whose screen stood still since the previous frame.
    pub(super) fn commands_frame(&mut self) {
        self.commands_take_replies();
        let panes: Vec<(String, String)> = self
            .views
            .iter()
            .map(|v| (v.pane.clone(), v.session.clone()))
            .collect();
        for (pane, session) in panes {
            let Some((screen, _)) = self.rt.screen(&session) else {
                continue;
            };
            if !self.command_pane_ok(&pane, &screen) {
                continue;
            }
            let key = super::command_results::cache_key(&screen);
            if self
                .commands
                .cache
                .get(&session)
                .is_some_and(|(have, _)| *have == key)
            {
                self.commands.refresh.seen.remove(&session);
                continue;
            }
            let standing = self.commands.refresh.seen.get(&session) == Some(&key);
            if !standing {
                // It moved: look once more next frame; while output flows there is a frame each
                // time anyway, and nothing is asked.
                self.commands.refresh.seen.insert(session.clone(), key);
                self.force_dirty = true;
            } else if !self.commands.refresh.asking.contains(&session)
                && self.commands.refresh.asked.get(&session) != Some(&key)
            {
                self.commands_ask(&session, key);
            }
        }
    }

    fn commands_ask(&mut self, session: &str, key: CacheKey) {
        let refresh = &mut self.commands.refresh;
        if refresh.worker.is_none() {
            refresh.worker = dispatch::Dispatch::start(self.rt.clone(), "window-commands");
        }
        let inbox = refresh.inbox.clone();
        let proxy = self.proxy.clone();
        let name = session.to_owned();
        let sent = refresh.worker.as_ref().is_some_and(|w| {
            w.submit(move |worker| {
                let items = list_from_core(|m, p| worker.call(m, p), &name);
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Reply {
                        session: name,
                        key,
                        items,
                    });
                }
                if let Some(proxy) = proxy {
                    let _ = proxy.send_event(UserEvent::CommandsReady);
                }
            })
        });
        if sent {
            refresh.asking.insert(session.to_owned());
            refresh.asked.insert(session.to_owned(), key);
        }
    }

    /// Takes the worker's answers into the list the window draws from.
    pub(super) fn commands_take_replies(&mut self) {
        let replies: Vec<Reply> = self
            .commands
            .refresh
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for reply in replies {
            self.commands.refresh.asking.remove(&reply.session);
            if let Some(items) = reply.items {
                self.commands_store(&reply.session, reply.key, items);
            }
            self.force_dirty = true;
        }
    }

    /// Waits (briefly) until every visible pane's list is certain. For tests and scripted
    /// captures, never the window.
    pub(super) fn settle_commands(&mut self) {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            self.commands_frame();
            let unsure = self.views.clone().iter().any(|v| {
                self.rt.screen(&v.session).is_some_and(|(screen, _)| {
                    self.command_pane_ok(&v.pane, &screen)
                        && self
                            .commands
                            .cache
                            .get(&v.session)
                            .is_none_or(|(have, _)| *have != super::command_results::cache_key(&screen))
                })
            });
            if !unsure {
                return;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }
}
