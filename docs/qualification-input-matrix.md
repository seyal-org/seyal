# Input and selection qualification matrix (#148)

What is proven by automated tests, and what a person still has to run. Nothing here is a pass until a
manual row says so with a platform and a commit. Keep the links; do not copy test bodies.

Automated paths: `core` = `crates/seyal-core/tests/`, `term` = `crates/seyal-term/src/app/`.

| Area | Automated evidence | Manual check (what to do) | Result | Platform | Commit |
|---|---|---|---|---|---|
| Select by drag, double and triple click | `term/mouse_tests.rs`: `dragging_across_cells_selects_exactly_that_text`, `a_double_click_selects_the_word_under_the_pointer`, `a_triple_click_selects_the_line`, `a_click_with_pointer_jitter_inside_its_cell_selects_nothing` | Select text in a shell and in a full-screen program | not-run | | |
| Copy the selection | `term/mouse_tests.rs`: `copy_puts_exactly_the_selected_text_on_the_clipboard_and_nothing_without_a_selection` (Copy writes exactly the selected text through the `Clipboard` trait, here a test stand-in, and nothing without a selection; the write to the system clipboard is not tested); policy tests: `core/clipboard_policy.rs`, `core/clipboard_security.rs` | Copy, paste into another app, compare | not-run | | |
| Multi-line paste accept or cancel | `term/key_tests.rs`: `a_risky_paste_is_a_persistent_prompt_that_cancels_by_default_and_by_click`, `a_pending_paste_is_sent_only_after_y_and_dropped_by_any_other_key`; `core/compat_pty.rs`: `paste_without_the_mode_is_plain_text_and_multiline_waits_for_confirmation`, `bracketed_paste_wraps_exactly_and_an_embedded_end_marker_is_removed`, `a_large_multiline_paste_arrives_complete_and_one_over_the_limit_is_refused` | Paste three lines at a prompt; accept once, cancel once | not-run | | |
| Mouse reporting and Shift override | `core/compat_pty.rs`: `mouse_encodings_and_modes_produce_the_exact_reports`; `term/mouse_tests.rs`: `a_program_that_asked_for_the_mouse_gets_the_click_and_shift_keeps_it_local` | Click and drag in vim or less with the mouse on | not-run | | |
| Alt and Option keys | `core/compat_pty.rs`: `alt_plain_characters_through_send_key_send_escape_prefixed_bytes`; `term/compat_tests.rs`: `option_and_alt_keys_from_the_window_reach_the_program_as_typed_or_escape_prefixed` | Type Option/Alt combinations on each layout in use | not-run | | |
| IME, dead keys, layouts | `term/compat_tests.rs`: `ime_commit_sends_each_committed_text_once_in_order_and_preedit_never_reaches_the_program` (scripted commits only) | Compose with a real input method and a dead-key layout | not-run | | |
| Scrollback and search | `term/mouse_tests.rs`: `the_wheel_scrolls_back_through_output_and_forward_again`; `term/command_tests.rs`: `scroll_commands_move_the_view_through_the_scrollback`; `term/compose_tests.rs`: `the_find_bar_shows_a_search_and_its_status` | Scroll back 1000 lines, search, return to the bottom | not-run | | |
| Alternate screen | `core/compat_pty.rs`: `alternate_screen_1049_restores_the_primary_screen_and_cursor`; `core/compat_apps.rs`: `vim_uses_the_alternate_screen_and_restores_the_shell` | Open and quit vim; the prompt and history are intact | not-run | | |
| Resize | `core/compat_pty.rs`: `resize_reaches_the_program_with_sigwinch_and_exact_dimensions_and_zero_sizes_are_survived`, `resize_reports_cell_pixels_through_the_real_pty`; `term/compose_tests.rs`: `a_window_that_is_resized_to_nothing_keeps_its_size` | Drag the window edge while a full-screen program runs | not-run | | |
| Focus after dismissing an overlay | `term/key_tests.rs`: `the_palette_leader_opens_the_overlays_and_escape_dismisses_each`, `the_newest_popup_is_dismissed_from_the_keyboard_and_the_chord_passes_on_when_none_is_up` | Open and dismiss each overlay; typing goes to the same pane | not-run | | |
| Keyboard-only operation, screen reader names | `term/accessibility_tests.rs`: `every_overlay_names_its_controls_and_puts_the_reader_focus_inside_it`, `approval_buttons_can_be_pressed_and_name_their_keyboard_shortcut`; `term/compat_tests.rs`: `every_interactive_accessibility_node_has_a_role_and_a_text_name_and_state_is_text`; bindings in `docs/term-keys.md` | Run `docs/accessibility.md` VoiceOver runbook; use the app with no pointer | not-run | | |
| Light and dark contrast, high DPI | none (visual) | Capture both themes at 1x and 2x; compare with `docs/screens/` | not-run | | |
| New user, no coaching | none | A person who has not seen Seyal finishes the quick start | not-run | | |

Result values: `pass`, `fail`, `blocked` (say why), `not-run`. Record the platform (OS, architecture, keyboard layout, input method) and the exact commit tested. Maintainer visual sign-off is separate and not recorded here.
