# Compatibility run

- Date (UTC): 2026-12-22T09:10Z
- Commit: 07de54e60fd7667d05df234a32ee29eaad4a2022
- Platform: Linux 7.2.12-orbstack-00394-gbecdd6130068 aarch64
- rustc: rustc 1.100.1 (20ddd0171 2026-11-25)
- VT engine: libghostty-vt 0.2.2 (Cargo.lock)
- Input method: scripted (session actions and winit-level IME commits); no OS input method or keyboard layout was exercised

| Program | Version |
| --- | --- |
| vim | VIM - Vi IMproved 9.1 (2024 Jan 02, compiled Nov 04 2026 22:12:34) |
| nvim | NVIM v0.10.4 |
| less | less 668 (GNU regular expressions) |
| top | installed, no version output |
| htop | htop 3.4.1 |
| tmux | tmux 3.5a |
| git | git version 2.47.3 |
| bash | GNU bash, version 5.2.37(1)-release (aarch64-unknown-linux-gnu) |
| zsh | zsh 5.9 (aarch64-unknown-linux-gnu) |
| fish | fish, version 4.0.2 |
| claude (not run live: needs an account) | not available |
| codex (not run live: needs an account) | not available |

## Tests

A test of a program that is not installed reports ok but is listed as not-available below; that is not a pass.

| Test | Result |
| --- | --- |
| `a_large_multiline_paste_arrives_complete_and_one_over_the_limit_is_refused` | ok |
| `a_wide_character_that_does_not_fit_wraps_whole_and_backspace_steps_over_it` | ok |
| `alt_letter_through_send_key_follows_the_keyboard_protocol_the_program_asked_for` | ok |
| `alt_plain_characters_through_send_key_send_escape_prefixed_bytes` | ok |
| `alt_with_typed_text_through_send_key_follows_the_platform_and_mode_1036` | ok |
| `alternate_screen_1049_restores_the_primary_screen_and_cursor` | ok |
| `an_image_that_claims_absurd_dimensions_is_refused_and_the_session_keeps_working` | ok |
| `app::compat_tests::every_interactive_accessibility_node_has_a_role_and_a_text_name_and_state_is_text` | ok |
| `app::compat_tests::ime_commit_sends_each_committed_text_once_in_order_and_preedit_never_reaches_the_program` | ok |
| `app::compat_tests::option_and_alt_keys_from_the_window_reach_the_program_as_typed_or_escape_prefixed` | ok |
| `application_cursor_keys_mode_changes_arrow_bytes_and_resets` | ok |
| `bash_interactive_session` | ok |
| `bracketed_paste_wraps_exactly_and_an_embedded_end_marker_is_removed` | ok |
| `cell_widths_and_cursor_positions_follow_unicode_for_every_sequence_kind` | ok |
| `committed_ime_text_arrives_once_in_order_without_loss` | ok |
| `ctrl_d_is_eof_to_a_line_reader_which_exits_cleanly_and_the_session_reports_it` | ok |
| `fish_interactive_session` | ok |
| `focus_reports_are_sent_only_when_the_program_asked_for_them` | ok |
| `git_and_pipelines_and_unicode_and_exit_status` | ok |
| `git_output_colours_and_a_pager_work_in_a_private_repository` | ok |
| `htop_launches_redraws_after_resize_and_quits` | ok |
| `hyperlinks_report_their_target_and_only_http_https_and_file_are_valid` | ok |
| `interactive_prompt` | ok |
| `invalid_utf8_becomes_replacement_characters_not_dropped_or_reordered_text` | ok |
| `less_pages_and_quits` | ok |
| `less_pages_searches_redraws_after_resize_and_leaves_the_screen_clean` | ok |
| `malformed_and_oversized_sequences_never_break_the_terminal` | ok |
| `mode_reports_follow_set_and_reset` | ok |
| `mouse_encodings_and_modes_produce_the_exact_reports` | ok |
| `nvim_paste_unicode_resize_mouse_and_exit` | ok |
| `osc52_writes_obey_policy_and_hostile_payloads_are_not_written` | ok |
| `osc7_directories_are_decoded_and_foreign_or_hostile_ones_are_ignored` | ok |
| `paste_without_the_mode_is_plain_text_and_multiline_waits_for_confirmation` | ok |
| `queries_get_the_documented_replies_and_unsupported_ones_get_none` | ok |
| `raw_mode_receives_ctrl_d_as_a_byte_and_exit_codes_and_signals_are_reported` | ok |
| `resize_reaches_the_program_with_sigwinch_and_exact_dimensions_and_zero_sizes_are_survived` | ok |
| `resize_reports_cell_pixels_through_the_real_pty` | ok |
| `send_key_text_over_16_bytes_is_refused_not_dropped` | ok |
| `the_cell_text_of_a_cluster_is_one_cell_and_spacers_follow_wide_cells` | ok |
| `the_kitty_keyboard_protocol_is_negotiated_per_program_and_popped_again` | ok |
| `tmux_runs_inside_the_terminal_and_a_command_in_it_works` | ok |
| `top_launches_redraws_after_resize_and_quits` | ok |
| `typed_text_and_keys_reach_the_program_byte_for_byte` | ok |
| `unsupported_protocols_are_ignored_without_reply_effect_or_lost_text` | ok |
| `vim_paste_unicode_resize_mouse_and_exit` | ok |
| `vim_uses_the_alternate_screen_and_restores_the_shell` | ok |
| `zsh_interactive_session` | ok |

## Programs (from COMPAT-RESULT lines)

| Id | Result | Detail |
| --- | --- | --- |
| editor-nvim | pass | NVIM v0.10.4 |
| editor-vim | pass | VIM - Vi IMproved 9.1 (2024 Jan 02, compiled Nov 04 2026 22:12:34) |
| git | pass | git version 2.47.3 |
| less | pass | less 668 (GNU regular expressions) |
| shell-bash | pass | GNU bash, version 5.2.37(1)-release (aarch64-unknown-linux-gnu) |
| shell-fish | pass | fish, version 4.0.2 |
| shell-zsh | pass | zsh 5.9 (aarch64-unknown-linux-gnu) |
| tui-htop | pass | htop 3.4.1 |
| tui-tmux | pass | tmux 3.5a |
| tui-top | pass | top from procps-ng 4.0.4 |

- test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 15.57s
- test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.74s
- test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.25s
- test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.60s
- test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 979 filtered out; finished in 0.12s
