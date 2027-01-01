//! The engine thread's loop: one owner of the terminal engine per session.

use super::colors::Cause;
use super::*;
use crate::engine::api::{MouseAction, MouseButton};

fn login_shell_is_foreground(
    login_shell: &std::sync::atomic::AtomicBool,
    shell_pid: Option<u32>,
    pty: &crate::lockrank::Ranked<Pty>,
) -> bool {
    login_shell.load(std::sync::atomic::Ordering::Acquire)
        && shell_pid
            .and_then(|pid| i32::try_from(pid).ok())
            .is_some_and(|pid| pty.locked().foreground() == Some(pid))
}

fn recover_local_shell_modes(
    engine: &mut VtEngine,
    login_shell: &std::sync::atomic::AtomicBool,
    shell_pid: Option<u32>,
    pty: &crate::lockrank::Ranked<Pty>,
) -> bool {
    if engine.shell_modes_may_need_recovery()
        && login_shell_is_foreground(login_shell, shell_pid, pty)
    {
        return engine.recover_shell_modes();
    }
    false
}

pub(super) fn run(
    engine: &mut VtEngine,
    rx: &Receiver<Msg>,
    writer: &mut crate::pty_input::InputQueue,
    shared: &(Mutex<Shared>, Condvar),
    wake: &dyn Fn(),
    (stop, interest, pty, input_control, person_draft): (
        &std::sync::atomic::AtomicBool,
        &Interest,
        &crate::lockrank::Ranked<Pty>,
        &crate::pty_input::InputControl,
        &PersonDraft,
    ),
    (cols, rows, login_shell, shell_pid, report_key): (
        u16,
        u16,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        Option<u32>,
        Option<String>,
    ),
) {
    if let Some(key) = report_key {
        engine.enable_command_results(key);
    }
    let mut done = false;
    let mut carried = false;
    let mut pending: Option<Msg> = None;
    let mut last_publish = std::time::Instant::now();
    let mut awaiting_input_echo = false;
    let mut output_at = None;
    let mut viewport_changed = false;
    let mut published_view = (cols, usize::from(rows), 0);
    let mut processed_screen_updates = 0;
    let mut carried_status = std::collections::VecDeque::new();
    let mut login_shell_seen = login_shell.load(std::sync::atomic::Ordering::Acquire);
    // Since when the program has been mid synchronized update.
    let mut repaint_since: Option<std::time::Instant> = None;
    while !done {
        if stop.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
        let first = match pending.take() {
            Some(m) => m,
            None => match repaint_since.filter(|_| carried) {
                // Something is held back: wake when it must be shown even if nothing arrives.
                Some(since) => match rx.recv_timeout(SYNC_MAX.saturating_sub(since.elapsed())) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => Msg::Tick,
                    Err(_) => break,
                },
                None => match rx.recv() {
                    Ok(m) => m,
                    Err(_) => break,
                },
            },
        };
        let mut dirty = false;
        let mut input_echo = false;
        let mut eof = false;
        let mut force_publish = false;
        let mut handoff_reply = None;
        let mut msg = Some(first);
        let mut batch = 0;
        // Bound the batch so continuous output still publishes scrolling updates.
        while let Some(m) = msg.take() {
            batch += 1;
            processed_screen_updates += usize::from(m.needs_screen_update());
            viewport_changed |= m.may_move_viewport();
            match m {
                Msg::Output(bytes, received_at, owned) => {
                    output_at = Some(received_at);
                    input_echo |= std::mem::take(&mut awaiting_input_echo);
                    let prompt_starts = engine.prompt_starts();
                    if owned {
                        engine.feed_history(&bytes);
                    } else {
                        engine.feed(&bytes);
                    }
                    if engine.prompt_starts() != prompt_starts {
                        recover_local_shell_modes(engine, &login_shell, shell_pid, pty);
                    }
                    let reply = engine.take_replies();
                    if !reply.is_empty() {
                        let _ = writer.write_all(&reply);
                    }
                    dirty = true;
                }
                Msg::CommandReport(payload, received_at) => {
                    engine.command_report(&payload, received_at);
                }
                Msg::ExportCommandResults(reply) => {
                    let _ = reply.send(engine.command_results_handoff());
                }
                Msg::RestoreCommandResults(state) => engine.restore_command_results(state),
                Msg::LoginShell => {
                    if recover_local_shell_modes(engine, &login_shell, shell_pid, pty) {
                        viewport_changed = true;
                        dirty = true;
                    }
                }
                Msg::Eof => {
                    shared.0.locked().eof = true;
                    eof = true;
                    dirty = true;
                }
                Msg::ChildExited(code, signal) => {
                    let mut s = shared.0.locked();
                    s.exit = Some(code);
                    s.exit_signal = signal;
                    drop(s);
                    eof = true; // publish now, not after a held-back repaint
                    dirty = true;
                }
                Msg::Key(mut k, option_as_alt, draft_revision) => {
                    if engine.modified_return_at_prompt(&k)
                        && login_shell_is_foreground(&login_shell, shell_pid, pty)
                    {
                        k.mods = Default::default();
                        k.text = None;
                    }
                    engine.set_option_as_alt(option_as_alt);
                    let encoded = engine.encode_key(&k);
                    engine.set_option_as_alt(false);
                    if let Ok(b) = encoded {
                        let written = !b.is_empty() && writer.write_all(&b).is_ok();
                        awaiting_input_echo |= written;
                        if written
                            && b.as_slice() == b"\r"
                            && let Some(revision) = draft_revision
                        {
                            person_draft.clear_if_current(revision);
                        }
                    }
                    // Typing returns the view to the live screen.
                    engine.scroll(Scroll::Bottom);
                    dirty = true;
                }
                Msg::ApprovalKeys(keys, foreground) => {
                    let mut bytes = Vec::new();
                    for key in keys {
                        match key.key {
                            crate::engine::api::Key::Char(c) if key.mods.alt && !key.mods.ctrl => {
                                let c = if key.mods.shift {
                                    c.to_ascii_uppercase()
                                } else {
                                    c
                                };
                                bytes.push(0x1b);
                                bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                            }
                            _ => {
                                if let Ok(encoded) = engine.encode_key(&key) {
                                    bytes.extend(encoded);
                                }
                            }
                        }
                    }
                    if !bytes.is_empty() && pty.locked().foreground() == Some(foreground) {
                        awaiting_input_echo |= writer.write_all(&bytes).is_ok();
                        engine.scroll(Scroll::Bottom);
                        dirty = true;
                    }
                }
                Msg::Raw(b) => {
                    awaiting_input_echo |= !b.is_empty() && writer.write_all(&b).is_ok();
                }
                Msg::RawAdmitted(bytes, reply, cancel) => {
                    if !cancel.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        let has_bytes = !bytes.is_empty();
                        let result = if has_bytes {
                            writer.try_write_bytes(bytes)
                        } else {
                            Ok(())
                        };
                        awaiting_input_echo |= has_bytes && result.is_ok();
                        let _ = reply.send(result);
                    }
                }
                Msg::Paste(t) => {
                    if let Ok(b) = engine.encode_paste(&t) {
                        let _ = writer.write_all(&b);
                    }
                }
                Msg::PasteAndSubmit(t, delay) => {
                    let enter = KeyPress {
                        key: crate::engine::api::Key::Enter,
                        mods: Default::default(),
                        text: Some("\r".into()),
                    };
                    if let (Ok(paste), Ok(enter)) =
                        (engine.encode_paste(&t), engine.encode_key(&enter))
                    {
                        let _ = writer.submit(paste, enter, delay);
                    }
                    engine.scroll(Scroll::Bottom);
                    dirty = true;
                }
                Msg::Mouse(e) => {
                    if let Ok(b) = engine.encode_mouse(&e)
                        && writer.write_all(&b).is_ok()
                        && !b.is_empty()
                        && e.action == MouseAction::Press
                        && e.button == Some(MouseButton::Left)
                        && !e.mods.shift
                    {
                        // A new press now belongs to the program. Drop the previous local selection.
                        let _ = engine.select(Select::Clear);
                        dirty = true;
                    }
                }
                Msg::Wheel(n) => {
                    let b = engine.wheel(n);
                    let _ = writer.write_all(&b);
                    dirty = true;
                }
                Msg::Scroll(s) => {
                    engine.scroll(s);
                    dirty = true;
                }
                Msg::Select(s) => {
                    let _ = engine.select(s);
                    dirty = true;
                }
                Msg::Resize(c, r, cell) => {
                    if let Some((w, h)) = cell
                        && engine.cell_size() != (w, h)
                    {
                        let _ = engine.set_cell_size(w, h);
                    }
                    let _ = engine.resize(c, r);
                    // The kernel size follows the grid, on this thread, in queue order.
                    let _ = pty.locked().resize_with_cell_size(c, r, cell);
                    dirty = true;
                }
                Msg::CellSize(w, h) => {
                    if engine.cell_size() != (w, h) {
                        let _ = engine.set_cell_size(w, h);
                        dirty = true;
                    }
                }
                Msg::Image(id, reply) => {
                    let _ = reply.send(engine.image(id));
                }
                Msg::Theme {
                    palette,
                    cursor_style,
                    cursor_blink,
                } => {
                    let _ = engine.set_theme(palette.as_ref());
                    shared
                        .0
                        .locked()
                        .colors
                        .note(Cause::Client, engine.colors());
                    if let Some(style) = cursor_style {
                        let _ = engine.set_default_cursor(style, cursor_blink.unwrap_or(true));
                    } else if let Some(blink) = cursor_blink {
                        let _ = engine.set_default_cursor_blink(blink);
                    }
                    dirty = true;
                }
                Msg::StartTheme(t) => {
                    let _ = engine.set_theme(Some(&t));
                    shared.0.locked().colors.note(Cause::Start, engine.colors());
                }
                Msg::Cursor(style, blink) => {
                    let _ = engine.set_default_cursor(style, blink);
                    dirty = true;
                }
                Msg::StartCursor(style, blink) => {
                    let _ = engine.set_default_cursor(style, blink);
                }
                Msg::Focus(f) => {
                    let b = engine.focus_report(f);
                    let _ = writer.write_all(&b);
                }
                Msg::Copy(reply) => {
                    let _ = reply.send(engine.selected_text().ok().flatten());
                }
                Msg::Search(q, case, limit, reply) => {
                    let _ = reply.send(engine.search(&q, case, limit).unwrap_or_default());
                }
                Msg::JumpPrompt(dir, reply) => {
                    let moved = engine.jump_prompt(dir);
                    dirty |= moved;
                    let _ = reply.send(moved);
                }
                Msg::ClickMove(x, y, reply, cancel) => {
                    let steps = if cancel.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        0 // the caller gave up first
                    } else {
                        engine
                            .screen()
                            .ok()
                            .and_then(|screen| crate::engine::clickmove::steps(&screen, x, y))
                            .unwrap_or(0)
                    };
                    if steps != 0 {
                        let arrow = KeyPress {
                            key: if steps < 0 {
                                crate::engine::api::Key::Left
                            } else {
                                crate::engine::api::Key::Right
                            },
                            mods: Default::default(),
                            text: None,
                        };
                        if let Ok(one) = engine.encode_key(&arrow) {
                            let _ = writer.write_all(&one.repeat(steps.unsigned_abs() as usize));
                        }
                    }
                    let _ = reply.send(steps);
                }
                Msg::Hyperlink(x, y, reply) => {
                    let _ = reply.send(engine.hyperlink_at(x, y).ok().flatten());
                }
                Msg::CommandResults(query, reply) => {
                    let shell_owns_view = shell_pid
                        .and_then(|pid| i32::try_from(pid).ok())
                        .is_some_and(|pid| pty.locked().foreground() == Some(pid));
                    let result = if shell_owns_view {
                        engine.command_results(query)
                    } else {
                        crate::engine::vt::command_results::Reply::Unavailable
                    };
                    let _ = reply.send(result);
                }
                Msg::Tick => {}
                Msg::History(back, count, styled, unwrap, reply) => {
                    let _ = reply.send(engine.history_text(back, count, styled, unwrap).ok());
                }
                Msg::HandoffBarrier(reply) => {
                    input_echo = true;
                    force_publish = true;
                    let barrier = input_control
                        .barrier(std::time::Instant::now() + std::time::Duration::from_secs(5))
                        .map_err(|e| e.to_string());
                    handoff_reply = Some((reply, barrier));
                }
                Msg::Shown(reply) => {
                    let captured = (|| {
                        let owned = engine.owned_history().ok()?;
                        let (text, _) = engine.history_text(0, usize::MAX, false, true).ok()?;
                        Some(Shown { text, owned })
                    })();
                    let _ = reply.send(captured);
                }
                Msg::CarriedState(reply) => {
                    let _ = reply.send(engine.carried_state());
                }
                Msg::HistoryReplay(reply) => {
                    let _ = reply.send(engine.history_replay().map_err(|_| EngineTimeout));
                }
                Msg::Stop => done = true,
            }
            if !done && !eof && batch < OUTPUT_QUEUE {
                msg = rx.try_recv().ok();
            }
        }
        let login_shell_now = login_shell.load(std::sync::atomic::Ordering::Acquire);
        if login_shell_now
            && !login_shell_seen
            && recover_local_shell_modes(engine, &login_shell, shell_pid, pty)
        {
            viewport_changed = true;
            dirty = true;
        }
        login_shell_seen = login_shell_now;
        let _ = writer.flush();
        for body in engine.take_status() {
            if carried_status.len() >= 64 {
                carried_status.pop_front();
            }
            carried_status.push_back(body);
        }
        // A short gap between read chunks is common even under a flood. Wait on
        // the channel until the next frame deadline instead of rebuilding the
        // screen for each gap. Publish the first output after input immediately
        // so interactive echo does not depend on the host's timer granularity.
        carried |= dirty;
        let until_publish = interest.gap().saturating_sub(last_publish.elapsed());
        if carried
            && !input_echo
            && !eof
            && !done
            && !until_publish.is_zero()
            && let Ok(next) = rx.recv_timeout(until_publish)
        {
            pending = Some(next);
            continue;
        }
        let dirty = std::mem::take(&mut carried);
        // A program mid-repaint (synchronized output) is not shown half drawn, for a bounded time.
        let repainting = engine.is_repainting();
        if !repainting {
            repaint_since = None;
        } else if repaint_since.is_none() {
            repaint_since = Some(std::time::Instant::now());
        }
        let forced =
            repainting && (force_publish || repaint_since.is_some_and(|t| t.elapsed() >= SYNC_MAX));
        if dirty && repainting && !forced {
            carried = true;
        }
        if dirty
            && (eof || !repainting || forced)
            && let Ok(screen) = engine.screen()
        {
            last_publish = std::time::Instant::now();
            let bell = engine.take_bell();
            let clip = engine.take_clipboard();
            let bracketed = engine.bracketed_paste();
            let colors = engine.colors();
            let view = (screen.cols, screen.rows.len(), screen.scroll.offset);
            // Take the baseline after the viewport change and any output in the
            // same publication. Only subsequent output can corroborate readiness.
            let baseline =
                (std::mem::take(&mut viewport_changed) && published_view != view).then(|| {
                    (
                        last_publish,
                        screen_fingerprint(&crate::runtime::screen_text(&screen)),
                    )
                });
            published_view = view;
            let mut s = shared.0.locked();
            s.generation = s.generation.saturating_add(1);
            if let Some(mut watch) = s.composer_watch
                && watch.changed_in(&s.screen, &screen)
            {
                watch.changed = s.generation;
                s.composer_watch = Some(watch);
            }
            s.screen = Arc::new(screen);
            s.colors.note(Cause::Program, colors);
            s.shell_phase = engine.shell_phase();
            s.input_clean = engine.workflow_input_clean();
            s.text_seen = engine.command_text_seen();
            s.kube_front = engine.kube_front();
            s.kube_fresh = engine.kube_fresh();
            s.changed = Some(std::time::Instant::now());
            s.output_at = output_at;
            // A status and the screen that accompanies it become visible together.
            for body in carried_status.drain(..) {
                if s.status.len() >= 64 {
                    s.status.pop_front();
                }
                s.status.push_back(body);
            }
            if baseline.is_some() {
                s.viewport_baseline = baseline;
            }
            s.retire_screen_updates(std::mem::take(&mut processed_screen_updates));
            s.bell |= bell;
            s.bracketed = bracketed;
            let room = crate::engine::api::MAX_CLIPBOARD_QUEUE.saturating_sub(s.clipboard.len());
            s.clipboard.extend(clip.into_iter().take(room));
            s.exited = s.eof && s.exit.is_some();
            drop(s);
            shared.1.notify_all();
            wake();
        } else if eof {
            let mut s = shared.0.locked();
            s.exited = s.eof && s.exit.is_some();
            drop(s);
            shared.1.notify_all();
            wake();
        } else if !dirty && processed_screen_updates != 0 {
            // A no-op request may finish without a frame. Retire it without
            // replacing the viewport baseline.
            viewport_changed = false;
            shared
                .0
                .locked()
                .retire_screen_updates(std::mem::take(&mut processed_screen_updates));
        }
        if let Some((reply, result)) = handoff_reply {
            let _ = reply.send(result);
        }
    }
}

impl super::Session {
    /// The live kernel grid, including before the engine publishes its first screen.
    pub(crate) fn placement_grid(&self) -> Option<(u16, u16)> {
        self.pty.locked().size()
    }
}
