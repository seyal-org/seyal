# Terminal keyboard bindings

Defaults live in `crates/seyal-term/src/keys.rs` (one table per platform, tested). A binding a person adds
(`keys.bind`, the `[keys]` config) wins over a default. Every command is a Core action, so a script
can do the same: `font.adjust`, `tab.broadcast`, `session.scroll`, `session.find`, `session.prompt_jump`,
`attention.jump`, `pane.reopen`, `pane.cycle`, `pane.break_out`, `session.link_at`.

## Defaults

| Command | macOS | Linux / other |
|---|---|---|
| New tab | ⌘T | Ctrl+Shift+T |
| Tab 1–9 | ⌘1–⌘9 | Ctrl+Shift+1–9 |
| Next / previous tab | ⌘⇧] / ⌘⇧[ | Ctrl+PageDown / Ctrl+PageUp |
| Split right / down | ⌘D / ⌘⇧D | Ctrl+Shift+D / Ctrl+Shift+E |
| Next / previous pane | ⌘] / ⌘[ (or click) | Ctrl+Shift+] / Ctrl+Shift+[ |
| Close pane (idle: at once with undo; running: asks in the pane) | ⌘W | Ctrl+Shift+W |
| Jump to the agent that wants you | ⌘J | Ctrl+Shift+J |
| Action palette | ⌘⇧P | Ctrl+Shift+P |
| Settings | ⌘, | Ctrl+, |
| Sidebar: full or rail | ⌘\ | Ctrl+Shift+\ |
| Show or hide the sidebar | ⌘⌥\ | Ctrl+Alt+\ |
| Right panel: changed files and diff / folder | ⌘⇧G / ⌘⇧O | Ctrl+Shift+G / Ctrl+Shift+O |
| Full screen | ⌃⌘F | F11 (F11 also on macOS) |
| Font larger / smaller / reset | ⌘= / ⌘- / ⌘0 | Ctrl+Shift+= / - / 0 |
| Copy / paste | ⌘C / ⌘V | Ctrl+Shift+C / V |
| Scroll a line | ⌘↑ / ⌘↓ | Ctrl+Shift+↑ / ↓ |
| Previous / next prompt | ⌘⌥↑ / ⌘⌥↓ | Ctrl+Shift+Alt+↑ / ↓ |
| Scroll page / top / bottom | ⇧PageUp / ⇧PageDown / ⇧Home / ⇧End | same |
| Find in scrollback | ⌘F | Ctrl+Shift+F |
| Reopen the last closed pane | ⌘⇧T (also ⌘P) | Ctrl+Shift+Z |
| Broadcast typing to every pane of the tab | ⌘⌥I | palette: `tab.broadcast` |
| Workspace quick slot 1–9 | ⌘⌥1–⌘⌥9 | Ctrl+Alt+1–9 |
| Right panel, Activity segment (agents and background work) | ⌘⌥0 | Ctrl+Alt+0 |
| Line start / end (to the program) | ⌘← / ⌘→ | Home / End |
| Delete to line start | ⌘⌫ | Ctrl+U (program's own) |
| Word left / right | ⌥← / ⌥→ | Ctrl+← / Ctrl+→ |
| Delete previous word | ⌥⌫ | Ctrl+W / Alt+Backspace (program's own) |
| Focus pane left / right | ⌘⌥← / ⌘⌥→ | Ctrl+Shift+← / → |
| Pop the focused pane out to float, or pop it back in | ⌘⌥O | Ctrl+Alt+O |

- Line editing keys go to the program, by what it is: at a shell prompt ⌘←/⌘→/⌘⌫ send ^A/^E/^U and ⌥←/⌥→/⌥⌫ (Linux Ctrl+←/→) send ESC b / ESC f / ESC DEL; in a full-screen program (alternate screen) ⌘←/⌘→ send Home/End in its cursor-key mode, ⌘⌫ sends ^U and the word keys keep the usual `CSI 1;3D` form; a program that enabled the kitty keyboard protocol gets that protocol's encoding. ⌘↑/⌘↓ stay window scroll, not program keys. This replaces the older ⌘←/⌘→ pane focus (now ⌘⌥←/⌘⌥→ on macOS; Linux keeps Ctrl+Shift+arrows).
- Closing the window (red button) and quitting (Cmd+Q on macOS) share one rule: you are asked only when something running would be lost, and then once. With programs or agents running, one dialog, "Close Seyal?" ("Quit Seyal?" for Cmd+Q), lists them (agents with their state, such as Working, Needs you or Idle; the first six, then "and N more"; idle shells are counted, not listed) and offers **Keep running in background and close/quit** (default, so Enter never ends work) and **Stop everything and quit** (Core's `app.quit_all` with `confirm: true`; every waiting agent request is withdrawn, so its agent hears a denial). Tab and Shift+Tab move Keep, Stop, "Change this in Settings", Cancel; Esc or Cmd+. cancels; a second Cmd+Q while it is open does nothing. There is no checkbox: the choice is the `quit.behavior` setting (`ask`, `keep`, `stop`; `stop` still asks while an agent is working or needs you). With nothing running there is no dialog: closing the window leaves the idle shells running and shows one system notification, once ever ("Seyal is still running in the background", recorded in the state directory, skipped when `notify.channel` is off); Cmd+Q ends them without a notice. The program list comes from `session.running`, which sees the program in front of each shell, work the shell left running behind its prompt (`cmd &`) and managed jobs: it cannot see inside ssh, tmux or a container (a pane running one shows as running that tool). The menu's Quit item and Dock > Quit end this window's process and the service keeps running, which is the same as choosing Keep running; only Cmd+Q and the window's close button show the dialog (accepted decision).
- Closing a pane asks only when something running would be lost, and then once, where the pane is. An idle pane (nothing in the foreground but its shell) closes at once and an undo toast ("Closed ...", Undo and Dismiss) stays for `mux.undo_close_secs` seconds (10 by default) on the wall clock, exactly as long as Core keeps the pane: it does not pause under the pointer, its Undo button goes when Core lets the pane go, it fades without motion when reduced motion is on, and it has no Undo when undo is 0 or the tab closed with the pane; its Undo reopens the most recently closed pane and says so if that is a different one; the planned `ui.toasts` preference will treat it as important, so only `off` hides it). Reopen (⌘⇧T, Ctrl+Shift+Z elsewhere, or the palette's Reopen closed pane) brings the pane back for `mux.undo_close_secs` seconds after the close, 10 by default and at most 300, with a new shell in the same folder; after that it stops for good. The strip and the toast say the real number of seconds. A pane running a program shows ONE dialog, centred over the window on a scrim and about 380 pt wide: the program's tile, `Close "name"?`, the running program, what keeps running and, when undo is on, a hint with the reopen chord as a keycap (⇧⌘T on macOS, from the keymap). **Cancel** is the default and focused, **Close Pane** is the red button; Esc cancels; Tab, the arrow keys and Enter move and press; Shift+Tab goes backward; every other key is swallowed while it is open, composed text from an input method included. The dialog is modal: a click on the scrim counts as Cancel and goes no further. A second close replaces an open strip, unless that pane is idle, which just closes. A pane with an agent request waiting says that closing denies it. The last pane of a tab names the tab; the last pane of a workspace (with another workspace left) says it cannot be undone, never has the red button as default and has no "Don't ask again". "Don't ask again" opens Settings at `confirm.pane`. A program in front of the shell and work the shell left running behind its prompt (`cmd &`) are both seen; a pane running ssh, tmux or a container shows as running that tool, since nothing inside can be seen. A pane that cannot be asked in place (not on screen, or nothing known about it) asks with the centred card instead of doing nothing. The dialog wraps to the window; in a very short window the note and rows drop first and the buttons always stay inside. Motion: it falls into place over 300 ms (10 pt and 3 % of scale, on a spring) and a popover over 240 ms; with reduced motion it simply appears.
- Other destructive actions (close tab, workspace or other panes, terminate, and the palette's quit and end all shells) ask with a card: the question, the pane/tab/workspace, what will end (the running program when there is one) and two buttons, [Cancel] and the red action. Cancel is focused first, so Enter cancels; Tab or the arrow keys move to the action, Enter presses the focused button, Esc cancels; both buttons are clickable and the card is an alert dialog to screen readers. Core still needs `confirm: true`; accepting the card sets it (`session.foreground` names the running program).
- Font zoom changes the shared `term.font_size` setting by one point (6–72), so it persists and every window follows.
- Find: type to search (the view jumps to the first match and marks it), Enter / Shift+Enter next / previous, Alt+C toggles case, Esc closes. The bar shows the match position (`3/12`) and `Aa` highlights when case matters.
- Broadcast marks every pane of the shown tab with a BROADCAST badge; typed text and IME input go to all of them. Paste still goes to the focused pane (use `pane.broadcast_text`).
- ⌘J / Ctrl+Shift+J cycles through blocked agents; a toast says so when none is waiting.
- ⌘⇧K / Ctrl+Shift+K opens or closes the Connections popover (the sidebar footer's host chip does the same). Up/Down walk this Mac and the saved hosts, then Add Host and Open SSH Pane Here; Left/Right choose among a row's actions (Focus, Open Pane, Connect, Reconnect or Retry); Enter runs the chosen one; typing filters; Esc closes. A rejected host key offers only Retry, which asks Core to try again and trusts nothing.
- ⌘⇧B / Ctrl+Shift+B opens or closes the bell's inbox (Needs you, Working, Done). Up/Down walk the entries, Left/Right/Tab the buttons of the selected one, Enter presses the focused button (Review, Reject, Answer, Show or Clear), Esc closes. Review opens the request card; Allow is only ever answered on the card that shows the whole request.
- Reopen restores the last closed pane in its place with a new shell in the same directory.
- Because they are now defaults above, these older leader keys moved: Linux zoom-pane (Ctrl+Shift+Z) is the header double-click or palette; Linux terminate-pane (Ctrl+Shift+E) is the palette; `Leader+=` / `+` resize actions, `Leader+0` and `Leader+1–9` slots moved as shown. Focus down is the arrow key (`Leader+J` is the jump).

## Mouse

- A plain click (no drag, no Shift) on the shell's command line moves the text cursor there by sending cursor keys, counting characters (wide characters, tabs, wrapped rows). It needs the prompt marks the shell integration reports (zsh, bash, fish 4) and does nothing on output rows, the prompt's own text, a full-screen program or a program that asked for the mouse; `terminal.click_to_move_cursor` (default on) turns it off. Core action: `session.click_cursor`. Shells in vi mode need their own bindings for the cursor keys.
- Click for a cell, double-click a word, triple-click a line; drag selects; Shift+click extends.
- Programs that ask for the mouse (vim `mouse=a`, htop, less) get clicks, drags and the wheel with their modifiers; hold **Shift** to select text instead.
- Wheel scrolls the pane under the pointer.
- Hold ⌘ (Linux Ctrl) over an `http`, `https` or existing local `file` address, or an OSC 8 link: it is underlined, the pointer becomes a hand, and a click opens it. Only `http`, `https` and `file` open (`link.validate` / `session.link_at`).
- Drag a tab along the tab strip to reorder it; an accent bar shows where it lands.
- To move a pane hold ⌘ (Linux Ctrl+Shift) and drag it from anywhere in the pane (the header drags it without a modifier): onto another pane's edge splits there, its middle swaps, a tab moves it into that tab, and the empty title bar moves it into a new tab. A preview shows the target. Panes keep their sessions. A pane alone in its tab cannot move to a new tab.
- Dropping files on the window types their shell-quoted paths into the pane under the pointer (the focused pane when none is); nothing is ever submitted. The pane under the dragged files is outlined while they hover; macOS sends no pointer events during a drag, so the window reads the pointer position itself.
- Drag a divider to resize; double-click a pane header to zoom.
- A popped-out pane floats above the tiles as a card (`pane.float`, `pane.dock`, `pane.float_rect`, `pane.float_toggle`; one per tab). Drag its header to move it; drag an edge or corner to resize it (the pointer shows the resize direction). It keeps a minimum size (280 x 170 pt) and stays inside the pane grid. The shell keeps running throughout; the terminal only changes its cell grid.

## Menu bar (macOS)

The menu bar (Seyal, File, Edit, View, Notifications, History, Window, Help) runs the same commands the keys run, and
shows no shortcut on any of its own items. Reason: an AppKit key equivalent can only be shown by registering it, and a registered
one is handled by the menu before the window sees the key, which would either steal a chord the terminal or the
keymap uses or fire a command twice. Seyal's own menu items therefore never react to keys; a later change will show the user's own bindings in the
menus. Seyal adds no shortcuts to its menus: its own
items carry none, Hide, Hide Others, Minimize and Quit are Seyal items rather than the system's ready-made ones (which
would bring ⌘H, ⌥⌘H, ⌘M, ⌘Q), and at start-up any key equivalent on one of Seyal's own items is cleared (Cmd+Q is
handled by the window, as before; a ⌘H or ⌘M binding of yours reaches the terminal or the keymap). macOS itself
adds items that carry the system's own shortcuts: Enter Full Screen (⌃⌘F) in View, and Emoji & Symbols (⌃⌘Space) and
Start Dictation in Edit. The menu receives a key press before Seyal's keymap does (winit does not override that), so
those chords always go to macOS first: by default nothing changes (⌃⌘F is also Seyal's full-screen key and does the
same thing), but if you rebind ⌃⌘F or ⌃⌘Space in `[keys]` / `keys.bind`, macOS takes the chord and your binding will
not run; use another chord. Whether Start Dictation and Emoji & Symbols work with Seyal's text input is unverified. It turns off the native tab commands, which it does not use. ⌘W closes the pane, so **Close Window** has no key.

## Settings window

On macOS, **Seyal > Settings…** in the app menu, ⌘, and the **Settings…** palette entry open the Settings sheet (elsewhere Ctrl+, and the palette entry do; there is no icon in the top bar). It lists every Core setting
on one of eleven pages: General, Interface, Themes, Terminal, Workspaces, Shortcuts, Agents, Browser, Notifications, Privacy and Advanced (sections, cards, labels, help and controls come from the registry). The settings that only suit a text file sit in Advanced under "Configuration file only", each with a Copy TOML button (`file_only` in `docs/config.md`). Changes apply at once, and a line at the foot of each page says where
settings are saved. Tab and Shift+Tab move between controls, Space or Enter presses, arrows move between a section's options, Esc
closes a popup, then clears the search, then closes the sheet. ⌘, (Ctrl+, elsewhere) opens it, as on the rest of the
platform; on macOS it used to be leader+`,` "previous workspace", which is now reached from the palette or the
workspace list.

## More

- `Cmd+Shift+P` (macOS) / `Ctrl+Shift+P` (other platforms), or **Command Palette…** in the menu: open the action palette. There is no search field in the title bar; the palette has only these two ways in. Every Core action, including templates and layout options, is available here. With nothing typed, the palette is a jump list: every tab of every workspace first (its program's tile, `workspace · folder`, the verified status, and ⌘1–⌘9 for the tabs of the active workspace), then Recent or Popular actions. A typed query also finds a tab by its workspace, folder or program; choosing one runs `tab.activate`, which switches workspace when it must.
- In palette: type to filter, `Up`/`Down` selects (and so does the pointer: hovering a row moves the selection), `Enter` runs or accepts a parameter, `Tab` includes advanced commands, `Esc` closes (the header shows an `esc` key cap). A row's shortcut is plain text at its right end, never a cap, so it reads on the selected row too; key caps appear only in the header and footer. The footer names only ↑↓ (move) and ↩ (open), and only while there are rows, with the caption "Every action is a typed Core action" at the right. Forms show no key footer.
- Tabs in the title bar are content-sized capsules; the active one also shows its folder. When they do not all fit, a `⋯` button after `+` opens a dropdown under it (also `Leader` then `S`): a filter, two-line rows (program tile, name, `~/folder · program`, the status or ⌘N, a check on the current tab), a list that scrolls by whole rows with the wheel, `Up`/`Down` or the pointer, and **New Tab** at the foot. `Enter` switches, `Esc` closes, and a click elsewhere closes it.
- Parameter prompts follow the action schema; a `confirm` parameter opens the confirmation card instead of a text box.
- `Cmd+Shift+A` / `Ctrl+Shift+A`: open pending approvals; `Y` allows (once, or the schedule; only while Allow is unlocked), `N` denies, `Tab` moves between the buttons (not hinted on the card), `Esc` sets the card aside without answering (it stays in the notification centre). The Y/N hints show only while the card has keyboard focus. A risky paste asks first: `Y` pastes, `N`/`Esc` cancels.
- `Cmd+Shift+H` / `Ctrl+Shift+H`: find visible URLs, paths and hashes across panes; arrows select, Enter or `1`–`9` copies, `O` opens a selected web URL, `Esc` closes.
- Pane leader: `Cmd` on macOS; `Ctrl+Shift` elsewhere.
- Leader+`D` / `S`: split right / down; leader+`W`: close pane (confirmation prompt).
- Leader+arrows: `pane.focus_directional`; leader+`H/K/L` are directional aliases (`J` is the attention jump).
- Leader+`Z`: zoom or restore; leader+`B`: balance; leader+`R`: rotate split.
- Leader+`P`: reopen the last closed pane.
- Leader+`PageUp` / `PageDown`: previous / next tab; leader+`,` / `.` or `Home` / `End`: previous / next workspace.
- Palette leader (Cmd+Shift on macOS, Ctrl+Shift elsewhere)+`Backspace`: dismiss the newest pop-up (errors stay up until dismissed; the notification centre keeps them).
- Leader+`T`: new tab; leader+`N`: new workspace.
- Leader+`M`: master-stack parameters; `C`: columns parameters.
- Leader then `Q` (a separate key press, unrelated to Cmd+Q, which quits): reorder pane; `I`: move pane; `A`: reorder tab. Resize ratio / percentage are palette actions.
- Leader+`X`: swap panes; `V`: multifocus; `U`: close other panes (confirmation); `E`: terminate pane (confirmation).
- Leader+`Y`: enter Core copy mode. Arrows or `H/J/K/L` move, `V` selects characters, `Shift+V` selects lines, `Ctrl+V` selects a rectangle, `Y` yanks to clipboard, `Esc` exits.
- Risky paste (control characters or several lines) asks for `Y` or `Esc`.
- Parameterized actions without a dedicated shortcut, including resize, reorder, move, templates and layout schemes, are run from the action palette.
- Pane leader + `?`: inspect effective key bindings and contextual conflict diagnostics (`showkeys` overlay); arrows scroll and `Esc` closes.
- Pane leader + `Tab`: enter window-management mode. `H/J/K/L` focus, `D/S` split, `Z` zoom; `Tab` or bare `Esc` exits. In ordinary terminal mode, printable keys and bare `Esc` go to the child.
- `term.focus_follows_pointer` optionally focuses the pane under the pointer; it is suspended during overlays and drag selection.
- Pane leader + `/`: search pane titles, tabs, workspaces, sessions and agents; pane results show their tab/workspace and Enter restores the matching workspace/tab and focuses that pane.
- Mouse selection uses one click for a cell, two for a word and three for a line; hold `Shift` while clicking to extend the current selection. With visible panes selected for multifocus, leader+`Y` enters copy mode for those panes; `Y` copies their selections in pane order.
- Right panel, Activity (⌘⌥0 / Ctrl+Alt+0): the agents and background work, with a status chip and subtitle each. Up/Down select, Enter or a click jumps to the pane, Esc gives the keyboard back; the same key closes it.
- Agent-backed panes show the agent name, state and state source in the pane header. New blocked/done transitions use a system notification only while the window is unfocused; focused windows do not receive system notifications.
- Hold the command key alone (Cmd on macOS, Ctrl+Shift elsewhere) for `ui.shortcut_hints_delay_ms` (450 ms) and a dark badge shows the chord on each sidebar tab row (⌘1–⌘9), rail item, title-bar tab, the toolbar buttons and the workspace button (its ⌥⌘ slot). The chords are read from the key table and from the user's own bindings of the same action; any other key, a click, a scroll or losing window focus cancels them, and they appear without animation. The workspace dropdown rows always show their ⌥⌘ quick slot (a new workspace takes the next free slot). `ui.shortcut_hints` turns it off.
- Title-bar buttons (sidebar, notifications, right panel, new tab, all tabs) show a tooltip after 450 ms with the action and its chords, for example "Sidebar  ⌘\ rail, ⌥⌘\ hide". A sidebar tab row or title-bar tab resting under the pointer for `ui.tab_hover_delay_ms` (600 ms) shows a 250 pt card of its panes (tile, name, folder, status); leaving or clicking hides it.
- The Keymap overlay lists each binding by the title the palette uses ("Go to Tab 1", "Split Pane Down"), with its chord as key caps in one right-hand column; the first row shown is selected and the list scrolls with the arrow keys. Search Panes lists every pane when nothing is typed and filters as you type; "No matching panes" appears only for a typed word that matches nothing.
- A tab that was not renamed (`name_is_custom` false) is titled with the project of its focused pane, in the sidebar, title bar, palette and accessibility tree alike: the nearest folder at or above the pane's working directory that holds a marker from `ui.project_markers` (default `.git,.hg,.jj,.svn`). Core reports it as the pane row's `project` (local panes of the active workspace, from the process-verified directory, never the home folder or above, symlinks not resolved, no ancestor walk past 32 levels, cached for 5 s). Without one the tab uses the pane's folder name. Term ignores a `project` that does not contain the pane's directory. An explicit name always wins. Paths shown in the pane header, the sidebar subtitle and the hover card write the home folder as `~` (the environment's `$HOME` and the account's home both count; Windows-style, UNC and `\\?\` paths follow the same rule in `place.rs`).
- Title-bar tabs share the bar's width and shrink as tabs are added, down to a minimum (108 pt, the active tab 132 pt). Past that the strip scrolls sideways with the wheel or trackpad, with fades at the edges that hide tabs, and the active tab is always scrolled into view (also for `⌘1`-`⌘9`). A capsule shows the tile, name, status and close button only; the path stays in the pane header and the hover card. The glide is skipped with reduced motion.
- The pane header's leading tile turns into a four-arrow move handle under the pointer (open hand; closed hand while dragging). The whole header starts the existing pane drag (`pane.retile`, `pane.swap`, `pane.move`, `pane.break_out`); the handle only shows that.
- Every pane header has Split Right, Split Down, Zoom Pane or Restore Pane, and Close Pane. A tab with more than one pane adds **Pop Out** (two overlapping squares, **Pop In** while the pane floats) at the left end of the row, where it is the first control to drop out of a narrow header (it needs about 270 pt). Hover over a button for its shortcut. Double-click the header to toggle zoom and return the pane to its previous tile.
- Drag a tiled pane by its top border: the center target preview swaps panes; edge previews retile the existing pane beside the target without restarting either session.
- Custom key bindings are stored by Core in `keybindings.json` under its state directory; `keys.bind` validates action IDs, contexts and chords/sequences before writing. A saved binding for an action that changes settings, approvals or access is ignored when the file is loaded, and `keys.doctor` reports it (not in release 2026.12.16). Multi-step sequences use space-separated chords (up to four); a pending prefix expires after 900 ms or cancels with `Esc`.
- Use the action palette's `session.insert_path` action to insert a quoted path; it never submits Enter. `tab.create` accepts `cwd` to start a new shell in an existing directory.
