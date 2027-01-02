# Terminal keyboard bindings

Window defaults live in `crates/seyal-term/src/keys.rs` and `crates/seyal-term/src/keys/window.rs`. A binding a person adds
(`keys.bind`, the `[keys]` config) keeps its action when a window default changes. Every command is a Core action, so a script
can do the same: `font.adjust`, `tab.broadcast`, `session.scroll`, `session.find`, `session.prompt_jump`,
`attention.jump`, `pane.reopen`, `pane.cycle`, `pane.break_out`, `session.link_at`.

## Defaults

| Command | macOS | Linux / other |
|---|---|---|
| New tab | ⌘T | Ctrl+Shift+T |
| New Agent Task | ⌥⌘N | none |
| Tab 1–9 | ⌘1–⌘9 | Ctrl+Shift+1–9 |
| Next / previous tab | ⌘⇧] / ⌘⇧[ | Ctrl+PageDown / Ctrl+PageUp |
| Split right / down | ⌘D / ⌘⇧D | Ctrl+Shift+D / Ctrl+Shift+E |
| Next / previous pane | ⌘] / ⌘[ (or click) | Ctrl+Shift+] / Ctrl+Shift+[ |
| Close pane (see confirmation rules below) | ⌘W | Ctrl+Shift+W |
| Jump to the next item needing attention (see targets below) | ⌘J | Ctrl+Shift+J |
| Action palette | ⌘⇧P | Ctrl+Shift+P |
| Settings | ⌘, | Ctrl+, |
| Sidebar: full or rail | ⌘\ | Ctrl+Shift+\ |
| Show or hide the sidebar | ⌘⌥\ | Ctrl+Alt+\ |
| Right panel: changed files and diff / folder | ⌘⇧G / ⌘⇧O | Ctrl+Shift+G / Ctrl+Shift+O |
| Full screen | ⌃⌘F | F11 (F11 also on macOS) |
| Font larger / smaller / reset | ⌘= / ⌘- / ⌘0 | Ctrl+Shift+= / - / 0 |
| Copy / paste | ⌘C / ⌘V | Ctrl+Shift+C / V |
| Scroll a line | ⌘↑ / ⌘↓ | Ctrl+Shift+↑ / ↓ |
| Previous / next prompt (**Not in release 1.0.0**) | ⇧⌘↑ / ⇧⌘↓ | Ctrl+Alt+Shift+PageUp / PageDown |
| Scroll page / top / bottom | ⇧PageUp / ⇧PageDown / ⇧Home / ⇧End | same |
| Find in scrollback | ⌘F | Ctrl+Shift+F |
| Quick Connect | ⌘⇧K | Ctrl+Shift+K |
| Choose Layout… (**Not in release 1.0.0**) | ⌘⇧L | Ctrl+Alt+Shift+L |
| Connections view | ⌘⌥⇧K | Ctrl+Alt+Shift+K |
| Undo / redo a Seyal edit (**Not in release 1.0.0**) | ⌘Z / ⇧⌘Z | Ctrl+Shift+Z / Ctrl+Alt+Shift+Z |
| Zoom or restore a pane (**Not in release 1.0.0**) | ⇧⌘↵ | None by default |
| Reopen the last closed pane or tab (**Not in release 1.0.0**) | ⇧⌘T | Ctrl+Alt+Shift+T |
| Broadcast typing to every pane of the tab | ⌥⌘I | Ctrl+Alt+Shift+I (**Not in release 1.0.0**) |
| Workspace quick slot 1–9 | ⌘⌥1–⌘⌥9 | Ctrl+Alt+1–9 |
| Right panel, Activity | ⌘⌥0 | Ctrl+Alt+0 |
| Line start / end (to the program) | ⌘← / ⌘→ | Home / End |
| Delete to line start | ⌘⌫ | Ctrl+U (program's own) |
| Word left / right | ⌥← / ⌥→ | Ctrl+← / Ctrl+→ |
| Delete previous word | ⌥⌫ | Ctrl+W / Alt+Backspace (program's own) |
| Focus pane left / right | ⌥⌘← / ⌥⌘→ | Ctrl+Shift+← / → |
| Focus pane above / below (**Not in release 1.0.0**) | ⌥⌘↑ / ⌥⌘↓ | Ctrl+Alt+Shift+↑ / ↓ |
| Pop the focused pane out to float, or pop it back in | ⌘⌥O | Ctrl+Alt+O |

In 1.0.0, macOS uses ⌘Z to zoom, ⌥⌘↑ / ⌥⌘↓ to jump between prompts, and ⇧⌘T or ⌘P to reopen. Linux uses Ctrl+Shift+Z to reopen.

Linux reserves bare Ctrl+Z, Ctrl+I and Ctrl+Shift+Enter for terminal programs. Choose **Zoom Pane** in the palette or assign it a shortcut. Ctrl+Shift+Y still enters copy mode. Ctrl+Shift+T still opens a tab and Ctrl+Shift+I still opens the move list, so reopening and broadcasting add Alt. Ctrl+Shift+Up/Down still scroll a line. Adding Alt focuses a pane above or below. Use Ctrl+Alt+Shift+PageUp/PageDown to jump between prompts.

- Line editing keys go to the program, by what it is: at a shell prompt ⌘←/⌘→/⌘⌫ send ^A/^E/^U and ⌥←/⌥→/⌥⌫ (Linux Ctrl+←/→) send ESC b / ESC f / ESC DEL; in a full-screen program (alternate screen) ⌘←/⌘→ send Home/End in its cursor-key mode, ⌘⌫ sends ^U and the word keys keep the usual `CSI 1;3D` form; a program that enabled the kitty keyboard protocol gets that protocol's encoding. ⌘↑/⌘↓ stay window scroll, not program keys. This replaces the older ⌘←/⌘→ pane focus (now ⌥⌘←/⌥⌘→ on macOS; Ctrl+Shift+Left/Right on Linux).
- The red close button and Cmd+Q on macOS use `quit.behavior`. With the default `ask` and running programs, agents or jobs, one dialog names the running app and lists them (agents with their state, such as Working, Needs you or Idle; the first six, then "and N more"; idle shells are counted, not listed) and offers **Keep running in background and close/quit** (default, so Enter never ends work) and **Stop everything and quit** (Core's `app.quit_all` with `confirm: true`; every waiting agent request is withdrawn, so its agent hears a denial). Tab and Shift+Tab move Keep, Stop, "Change this in Settings", Cancel; Esc or Cmd+. cancels; a second Cmd+Q while it is open does nothing. There is no checkbox: the choice is the `quit.behavior` setting (`ask`, `keep`, `stop`; `stop` still asks if a request is pending or an agent is working, blocked or has unknown state). With `ask` and no work running, closing and quitting both keep shells running quietly. Confirmation checks include background commands such as `cmd &` even when `activity.ignore` hides them from Activity. If running state cannot be read, Seyal asks for explicit stop confirmation. Use `quit.behavior = "keep"` to keep running without a dialog even when work is active. The list sees ssh, tmux or a container as the running program without seeing work inside it.
- Closing a pane can retain its live shell for `mux.undo_close_secs` seconds (10 by default, up to 300). Undo restores that session while it is retained, provided its tab is still open and unchanged. Closing a tab retains the shells of all its panes the same way, and the same reopen action (`pane.reopen`) brings back the most recent close, pane or tab, with the tab in its old place. The window also removes a tab that closing its last pane emptied; that tab and pane come back together. Setting the timeout to 0 ends the shell immediately.
- `confirm.pane` controls confirmation for a pane with running work, including background commands hidden from Activity by `activity.ignore`. A pending request from an agent in the pane or a close that also removes the workspace still prompts. When Seyal asks inside a pane, **Cancel** is selected first. An eligible close can offer **Undo** when pop-ups are enabled.
- Closing a tab or workspace can skip its card when the corresponding `confirm.tab` or `confirm.workspace` setting is off and no agent or foreground program is detected. The card checks foreground work, so background commands alone do not force a prompt. Closing other panes, closing other tabs and terminating a pane always ask. On these cards, Cancel is focused first. Tab or the arrow keys move focus, Enter presses the focused button, and Esc cancels. Both buttons are clickable and the card is an alert dialog to screen readers.
- To stop all shells, search the palette for and choose **Quit Seyal and End All Shells** (`core.stop`), and confirm in the card even if the running list is empty. The saved layout is kept.
- Font zoom changes the shared `term.font_size` setting by one point (6–72), so it persists and every window follows.
- Find: type to search (the view jumps to the first match and marks it), Enter / Shift+Enter next / previous, Alt+C toggles case, Esc closes. The bar shows the match position (`3/12`) and `Aa` highlights when case matters.
- Broadcast marks every pane of the shown tab with a BROADCAST badge; typed text and IME input go to all of them. Paste still goes to the focused pane (use `pane.broadcast_text`).
- ⌘J / Ctrl+Shift+J cycles through blocked agents and panes with pending requests. A toast says when no target is waiting.
- **Choose Layout…** opens a preview for the current tab. Use the arrow keys to preview, Enter to keep, Option+Enter (Alt+Enter on Linux) to open in a new tab, or Esc to cancel. The palette and the macOS View menu also open it.
- **Quick Connect and Connections**. ⌘⇧K / Ctrl+Shift+K opens or closes Quick Connect, a card over the window. ⌘⌥⇧K / Ctrl+Alt+Shift+K opens or closes Connections, a view over the panes; the host chip in the sidebar footer opens it too. The palette has **Connections** (Quick Connect) and **Manage Connections**. While either is open, or a pane chip's menu is, keys, typed and pasted text, dropped files, clicks and the wheel reach no pane. ⌘ in this list is Ctrl on Linux and ⌥ is Alt.

| Where | Key | Does |
|---|---|---|
| Quick Connect | ↑ ↓, or type | Choose a row, or filter and read an address |
| Quick Connect | Return | If the host is open, go to its pane. If not, open a new tab |
| Quick Connect | ⌘Return | Always a new tab |
| Quick Connect | ⌥Return | Always a split to the right |
| Quick Connect | ⇥ or ⌘K | What the selected host can do. On a row with buttons, ⇥ and ⇧⇥ move through them |
| Quick Connect | ⌘I | Host details |
| Quick Connect | esc | Close; with a pill, go back one level |
| Scope word (`ssh`, `k8s`, `forward`, …) | space or ⇥ | Make the word a pill. Works in the command palette and Quick Connect only, never in a terminal pane |
| Pill | ⌫ in an empty field, or esc | Remove the pill, or go back one level |
| Pill, on a host | ⇥ or ⌘K | The host's actions (⇥ on the palette too) |
| Connections | ⇥ and ⇧⇥ | Move between the header, rail, list and panel |
| Connections | ↑ ↓, or type | Choose a row or section, or search |
| Connections | ← → | Fold or open a group; move along the header |
| Connections | Return, ⌘Return, ⌥Return | The same rule as Quick Connect |
| Connections | ⇧↑ ⇧↓ | Select several hosts |
| Connections | ⌘K | The selected host's menu |
| Connections | ⌘I | Edit the selected host, starting at its address |
| Connections, Quick Connect | ⌃D (`palette.favorite_key`) | Add or remove a favorite |
| Connections | esc | Back one step: the panel over the list, the search, the selection, then the view |
| Kubernetes page | Return, ⌥Return | A shell, or the highlighted pod action, in a new tab or a split |
| Card under an ended pane | Return | Press its first button (not while input goes to several panes) |

The palette's row actions key (`palette.actions_key`; ⌘K or Ctrl+K) and `palette.favorite_key` are the settings these follow. The two window chords can be rebound with `keys.bind`.
- ⌘⇧B / Ctrl+Shift+B opens or closes the bell's inbox. Up/Down walk the entries, Left/Right/Tab the buttons of the selected one, Enter presses the focused button (Review, Reject, Answer, Show, Snooze or Clear), Esc closes. Snooze and Clear on a finished or failed agent hide its outcome (see `docs/panels.md`). After ⌘J or Show, keys go to the pane that was revealed. Review opens the request card; Allow is only ever answered on the card that shows the whole request.
- To zoom, you can also double-click the pane header or choose **Zoom Pane** in the palette. To end a pane’s process, choose **End Pane's Process** in the palette and confirm.

## Look up a key or arrange panes (**Not in release 1.0.0**)

In **Settings > Shortcuts**, use **Press a key to find what it does**. The lookup reports the binding active in the workspace, **Not used**, or **Taken by macOS**. The built-in macOS list is Command+Tab and Shift+Command+Tab (app switching), Option+Command+Esc (Force Quit), Command+Space (Spotlight), Control+Command+F (Enter Full Screen), and Control+Command+Space (Emoji & Symbols). Select a listed chord to inspect it because the system intercepts its key event.

Choose **Arrange Panes** from the palette or **View** menu on macOS. The hint appears after 500 ms without input. It lists every available next key, including Esc and Tab to finish. The window reads those labels and dispatches the keys from the same table.

After an upgrade, **What’s New** lists changed shortcuts in the notification area once you pause and finish composing text. It identifies keys that kept a personal binding. Typing again or dismissing it closes the notice for good. At startup, only new or reassigned shortcuts since 1.0.0 wait for the saved keymap.

## Text fields in forms (**Not in release 0.0.1-beta.6**)

Single-line and multiline fields share one editor (`crates/seyal-term/src/text_edit.rs`); its `edit_command` table is the keymap for each platform and is tested for both. These keys are fixed, not bindings.

- Both: arrows move (with Shift they select), Home/End, Backspace and Delete, mouse click, drag, Shift+click, double-click a word, triple-click a line, wheel over a long multiline field. In a multiline field Up/Down and PageUp/PageDown move by visual line, Return adds a line and ⌘Return / Ctrl+Enter runs the form. Tab leaves the field.
- macOS: ⌥←/→ words; ⌘←/→ line ends; ⌘↑/↓ text ends; ⌥⌫/⌥⌦ a word; ⌘⌫/⌘⌦ to the line's start or end; ⌘A/C/X/V/Z and ⇧⌘Z; ⌃A/E/F/B/N/P/D/H/K (⌃V also pastes).
- Linux: Ctrl+←/→ words; Ctrl+Home/End text ends; Ctrl+Backspace/Delete a word; Ctrl+A/C/X/V/Z, Ctrl+Y and Ctrl+Shift+Z.
- Linux also: Shift+Insert pastes, Ctrl+Insert copies, Shift+Delete cuts. Alt with a letter types nothing; AltGr characters type as usual. (**Not in release 0.0.1-beta.6**)
- The comment box and the send sheet's message use the same editor. In them and in form fields a held key repeats typing, a new line, undo/redo, movement and delete, never submit or a button; the input method's candidates open at the caret; and the wheel over a comment longer than its box scrolls the comment, then the diff. (**Not in release 0.0.1-beta.6**)
- While a text field has the keyboard, undo and redo apply to that field.
- Not yet on this editor: the palette search, the Settings search and text settings, the rename prompts, find in scrollback, the confirmation word, and the Connections view and new-host fields.

## Mouse

- A plain click (no drag, no Shift) on the shell's command line moves the text cursor there by sending cursor keys, counting characters (wide characters, tabs, wrapped rows). It needs the prompt marks the shell integration reports (zsh, bash, fish 4) and does nothing on output rows, the prompt's own text, a full-screen program or a program that asked for the mouse; `terminal.click_to_move_cursor` (default on) turns it off. Core action: `session.click_cursor`. Shells in vi mode need their own bindings for the cursor keys.
- Click for a cell, double-click a word (wide characters next to each other, such as Japanese text, count as one word), triple-click a line; drag selects; Shift+click extends.
- Programs that ask for the mouse (vim `mouse=a`, htop, less) get clicks, drags and the wheel with their modifiers; hold **Shift** to select text instead. A plain left press forwarded to a program clears Seyal’s selection in that pane.
- Wheel scrolls the pane under the pointer.
- Hold ⌘ (Linux Ctrl) over an OSC 8 hyperlink, plain address, or inline Markdown link. The link is underlined and the pointer becomes a hand when it can be followed. A click opens HTTP or HTTPS in the browser, or opens a supported local document in its default app. Other ordinary files and folders are revealed in the file manager. Scripts, programs and bundles are refused. Relative paths use the verified working directory of a local pane. Missing paths and refused targets explain why the link could not be followed (`link.validate` / `session.link_at`).
- Drag a tab along the tab strip to reorder it; an accent bar shows where it lands.
- To move a pane, drag from its program tile or a clear part of its header, or hold ⌘ (Linux Ctrl+Shift) and drag from the terminal content. Drop it on another pane’s edge to split there, on its middle to swap, or on a tab to move it there. Drop it on empty title-bar space to create a new tab. A preview shows the target. Panes keep their sessions. A pane alone in its tab cannot move to a new tab.
- Dropping files on the window types their shell-quoted paths into the pane under the pointer (the focused pane when none is); nothing is ever submitted. The pane under the dragged files is outlined while they hover; macOS sends no pointer events during a drag, so the window reads the pointer position itself.
- Drag a divider to resize, or double-click a clear part of a pane header to zoom.
- A popped-out pane floats above the tiles as a card (`pane.float`, `pane.dock`, `pane.float_rect`, `pane.float_toggle`; one per tab). Drag a clear part of its header to move it, or drag an edge or corner to resize it (the pointer shows the resize direction). It keeps a minimum size (280 x 170 pt) and stays inside the pane grid. The shell keeps running throughout; the terminal only changes its cell grid.

## Menu bar (macOS)

The menu bar (Seyal, File, Edit, View, Notifications, History, Window, Help) exposes window actions.
Seyal clears key equivalents from its own items at startup because AppKit would otherwise handle those keys before the window.
Seyal’s menu items do not register native key equivalents. Available shortcuts are displayed as menu text. The window handles Cmd+Q through `quit.behavior`,
and choosing Quit from the app menu still leaves the background service running. macOS itself
adds items that carry the system's own shortcuts: Enter Full Screen (⌃⌘F) in View, and Emoji & Symbols (⌃⌘Space) and
Start Dictation in Edit. The menu receives a key press before Seyal's keymap does (winit does not override that), so
those chords always go to macOS first: by default nothing changes (⌃⌘F is also Seyal's full-screen key and does the
same thing), but if you rebind ⌃⌘F or ⌃⌘Space in `[keys]` / `keys.bind`, macOS takes the chord and your binding will
not run; use another chord. Whether Start Dictation and Emoji & Symbols work with Seyal's text input is unverified. It turns off the native tab commands, which it does not use. ⌘W closes the pane, so **Close Window** has no key.

## Settings window

On macOS, **Seyal > Settings…** in the app menu, ⌘, and the **Settings…** palette entry open the Settings sheet (elsewhere Ctrl+, and the palette entry do; there is no icon in the top bar).
The Settings sheet organises common settings into eleven pages: General, Interface, Themes, Terminal, Workspaces, Shortcuts, Agents, Browser, Notifications, Privacy and Advanced (sections, cards, labels, help and controls come from the registry). Themes offers Appearance as System, Light or Dark. The linked [configuration reference](config.md) lists every Core setting. Settings that only suit a text file sit in Advanced under "Configuration file only", each with a Copy TOML button (`file_only` in `docs/config.md`). Changes apply at once. When there is room, the footer says where settings are saved. Tab and Shift+Tab move between controls, Space or Enter presses, arrows move between a section's options, Esc
closes a popup, then clears the search, then closes the sheet. ⌘, (Ctrl+, elsewhere) opens it, as on the rest of the
platform; on macOS it used to be leader+`,` "previous workspace", which is now reached from the palette or the
workspace list.

## More

- Press Cmd+Shift+P on macOS or Ctrl+Shift+P elsewhere, or click **Jump to anything** when shown in the title bar, to open the action palette. Type to filter, use Up and Down to highlight a result, then press Enter. Esc closes the palette.
- Choose **Close Pane** in the palette, or use **Cmd+W** on macOS or **Ctrl+Shift+W** elsewhere, to close the focused pane.
- Everyday words find commands: "ssh", "preferences" and "undo close" reach **Connections**, **Reset Settings…** and **Reopen Last Closed**. Search "recover" to open **Recently Closed**. "start agent", "launch agent" and "ai" reach **New Agent Task…**, a main command, without **Tab**. It asks for the task; the agent, a new worktree and branch (or this folder) and approvals are preset, Option-Enter opens it beside the pane, and Esc keeps the draft. A catalogue entry's `keywords` list holds these words, and a user adds more under `[actions."<id>"]` in `config.toml`. `palette.favorite_key` (default Ctrl+D) adds the selected command to **Favorites**, listed first when nothing is typed and kept in `palette.favorites`; the same key takes it out, and the palette's bottom line shows it. The key must hold ctrl, alt or cmd, and a `palette`-context binding on the same chord is reported in `keys.conflicts` `problems`. A row says "Its shortcut does something else in <context>" when a narrower context rebinds its chord (the data is Core's `keys.conflicts`). **Keyboard Shortcuts…** opens the key list: every binding a conflict touches is marked, the footer counts the conflicts, and it names the first binding the config file's `[keys]` table or the saved bindings file asked for and did not get (`keys.conflicts` `problems`); **Settings > Shortcuts** says the same. Every decision card is walked by key in tests (`cancel_audit_tests`, `decision_keys_tests`, `quit_tests`, `request_ui_tests`, `confirm_flow_tests`): each opens on its safe answer except Stop All, which opens on Stop, and an agent's question, which opens on Send; Esc never changes anything; Tab then Enter accepts, except on the two cards that need a typed word, where nothing accepts until the word matches. The list is [palette entries and decision surfaces](design/palette-and-decisions.md).
- **⌘K** (Ctrl+K elsewhere; `palette.actions_key`, empty means the platform's own) on a highlighted row of the palette or one of its pick lists opens that row's actions in the same list, under a token naming the row; Enter runs the highlighted item with the row filled in, Esc returns to the row. Items come from Core: `actions.search {row: kind}` lists the catalogue's `row` entries for a row of that kind (layout, agent, tab, pane, workspace) in `rank` order, each one a typed action with the parameter the row fills, the values the item decides and whether the action destroys something (then it asks first). **Show Changes** is `agent.focus {agent, panel: "changes"}`: it focuses that agent's pane and shows the right panel's Changes view. The key is not read in a terminal pane.
- **Actions** is a section in the results. With nothing typed, **Tabs** lists tabs from every workspace above the command suggestions. Type a workspace, folder or program name to find a tab, then press Enter to switch to it. Press Tab on a command that is a single choice, such as a saved layout, to open its choices; on any other row Tab does nothing. In a form, Tab moves between controls, Enter submits or activates a focused button, and Esc returns to the list if the form was opened from it.
- When title-bar tabs overflow and there is room for **⋯**, it opens a filterable list. **Cmd+Shift+S** on macOS or **Ctrl+Shift+S** elsewhere also opens it. Enter switches tabs and Esc closes the list. The **⋯** button is after **+** and the list uses two-line rows. Tabs are content-sized capsules. Hover over one for a card showing up to six pane names, plus **+N more** when there are additional panes.
- The **New Tab**, **Split Pane** and **Split Pane Down** presets run at once. When a command prompts for parameters, `confirm` opens a confirmation card.
- `Cmd+Shift+A` / `Ctrl+Shift+A`: open pending approvals; `Y` allows (once, or the schedule; only while Allow is unlocked), `N` denies, `Tab` moves between the buttons (not hinted on the card), `Esc` sets the card aside without answering (it stays in the notification centre). The Y/N hints show only while the card has keyboard focus. A risky paste asks first: `Y` pastes, `N`/`Esc` cancels.
- `Cmd+Shift+H` / `Ctrl+Shift+H`: find visible URLs, paths and hashes across panes; arrows select, Enter or `1`–`9` copies, `O` opens a selected web URL, `Esc` closes.
- Pane leader: `Cmd` on macOS; `Ctrl+Shift` elsewhere.
- Leader+`D` / `S`: split right / down; leader+`W`: close pane using the confirmation rules above.
- Use the directional focus shortcuts above for the pane beside, above or below. Leader+`H/K/L` are directional aliases (`J` is the attention jump).
- Leader+`B` balances panes and leader+`R` rotates a split.
- Leader+`PageUp` / `PageDown`: previous / next tab; leader+`,` / `.` or `Home` / `End`: previous / next workspace.
- Palette leader (Cmd+Shift on macOS, Ctrl+Shift elsewhere)+`Backspace`: dismiss the newest pop-up (errors stay up until dismissed; the notification centre keeps them).
- Leader+`T`: new tab; leader+`N`: new workspace.
- Leader+`M`: master-stack parameters; `C`: columns parameters.
- To reorder a pane or tab, search the palette for **Reorder Pane** or **Move Tab…**. Press **Cmd+I** on macOS or **Ctrl+Shift+I** elsewhere to open **Move Pane…**, one list of places for the pane (**Not in release 1.0.0**). Right-click a tab and choose **Move into Another Tab…** for the same list.
- Leader+`X`: swap panes; `V`: multifocus; `U`: close other panes (confirmation); `E`: terminate pane (confirmation).
- Leader+`Y`: enter Core copy mode. Arrows or `H/J/K/L` move, `V` selects characters, `Shift+V` selects lines, `Ctrl+V` selects a rectangle, `Y` yanks to clipboard, `Esc` exits.
- Risky paste (control characters or several lines) asks for `Y` or `Esc`.
- To resize by number, search the palette for **Resize Pane…** (a ratio from `0.05` to `0.95`) or **Resize Pane to Percentage…** (`5` to `95`, or a preset such as `half`). The form starts with the current pane. See [layout commands](https://seyal-org.github.io/seyal/terminal/layout/#choose-a-layout-scheme) for columns, master stack and saved layouts.
- For split styles, choose **Choose Split Style…** (`alternating`, `spiral`, `longest_side` or `aspect_sensitive`).
- Pane leader + `?`: inspect effective key bindings and contextual conflict diagnostics (`showkeys` overlay); arrows scroll and `Esc` closes.
- Pane leader + `Tab`: enter window-management mode. `H/J/K/L` focus, `D/S` split, `Z` zoom; `Tab` or bare `Esc` exits. In ordinary terminal mode, printable keys and bare `Esc` go to the child.
- `term.focus_follows_pointer` optionally focuses the pane under the pointer; it is suspended during overlays and drag selection.
- Pane leader + `/`: search pane titles, tabs, workspaces, sessions and agents; pane results show their tab/workspace and Enter restores the matching workspace/tab and focuses that pane.
- Mouse selection uses one click for a cell, two for a word and three for a line; hold `Shift` while clicking to extend the current selection. With visible panes selected for multifocus, leader+`Y` enters copy mode for those panes; `Y` copies their selections in pane order.
- Right panel, Activity (⌘⌥0 / Ctrl+Alt+0): lists agents and background work across the runtime, including jobs without a pane. Use Up and Down to select a row. Enter or a click jumps to the pane when the row has a pane location. Esc gives the keyboard back, and the same shortcut closes the panel.
- Agent-backed panes show the agent name, state and state source in the pane header. Core suppresses alerts when a focused window shows the agent’s tab, even if a different pane has keyboard focus. See [Notifications](https://seyal-org.github.io/seyal/terminal/notifications/#receive-system-notifications).
- Hold Cmd on macOS or Ctrl+Shift elsewhere for `ui.shortcut_hints_delay_ms` (450 ms). Badges show on visible tabs 1–9 in the active workspace, workspaces with quick slots, and the Sidebar, Changes, Notifications and New Tab controls when shown. They use the key table and any user binding for the same action. Another key, a click, a scroll or losing window focus hides them. They appear without animation. `ui.shortcut_hints` turns them off.
- Title-bar buttons (sidebar, notifications, right panel, new tab, all tabs) show a tooltip after 450 ms with the action and its chords, for example "Sidebar  ⌘\ rail, ⌥⌘\ hide". Hover over a sidebar tab row or title-bar capsule in the active workspace for `ui.tab_hover_delay_ms` (600 ms) to see up to six pane names, plus **+N more** for additional panes. The card shows each pane’s custom name, folder basename or **Terminal**, and shows the program and status when available and enabled. Leaving or clicking hides it.
- The Keymap uses palette titles and shows shortcuts on the right. Search Panes lists every pane before you type.
- A tab that was not renamed (`name_is_custom` false) is titled with the project of its focused pane, in the sidebar, title bar, palette and accessibility tree alike: the nearest folder at or above the pane's working directory that holds a marker from `ui.project_markers` (default `.git,.hg,.jj,.svn`). Core reports it as the pane row's `project` (local panes of the active workspace, from the process-verified directory, never the home folder or above, symlinks not resolved, no ancestor walk past 32 levels, cached for 5 s). Without one the tab uses the pane's folder name. Term ignores a `project` that does not contain the pane's directory. An explicit name always wins. Paths shown in the pane header, the sidebar subtitle and the hover card write the home folder as `~` (the environment's `$HOME` and the account's home both count; Windows-style, UNC and `\\?\` paths follow the same rule in `place.rs`).
- Title-bar tabs share the bar's width and shrink as tabs are added, down to a minimum (108 pt, the active tab 132 pt). Past that the strip scrolls sideways with the wheel or trackpad, with fades at the edges that hide tabs, and the active tab is always scrolled into view (also for `⌘1`-`⌘9`). A capsule shows the tile, name and status. A close button appears on the active or hovered capsule when fully in view. Find the path in the pane header. The glide is skipped with reduced motion.
- The pane header's leading tile turns into a four-arrow move handle under the pointer (open hand; closed hand while dragging). Start the drag on that tile or a clear part of the header. Pressing a header button runs its action, including **Close Pane**.
- When headers are enabled, controls appear on the focused or hovered pane as space allows. The controls include split, zoom or restore, and close. A tab with more than one pane adds **Pop Out** (two overlapping squares, **Pop In** while the pane floats) at the left end of the row, where it is the first control to drop out of a narrow header (it needs about 270 pt). Hover over a visible button for its shortcut. Double-click a clear part of the header to toggle zoom and return the pane to its previous tile.
- Drag a tiled pane by its program tile or clear header area: the center target preview swaps panes; edge previews retile the existing pane beside the target without restarting either session.
- Custom key bindings are stored by Core in `keybindings.json` under its state directory; `keys.bind` validates action IDs, contexts and chords/sequences before writing. A saved binding for an action that changes settings, approvals or access is ignored when the file is loaded, and `keys.doctor` reports it. Multi-step sequences use space-separated chords (up to four); a pending prefix waits for the next key (or expires after `keys.sequence_timeout_ms` when that is set; 0, the default, never) and cancels with `Esc`, a click, a paste, composed text, losing focus, a card or list opening, or a change of pane or tab. After 0.5 s the window lists the keys that can follow, a key with nothing bound is not typed into the shell, and the prefix pressed twice goes to the program. A pane whose front program is in `keys.prefix_programs` (default `tmux`), or a server pane when `keys.prefix_on_server` is on, keeps the prefix.
- **Insert File Path…** types a quoted path into the focused session’s shell without submitting it. `tab.create` accepts `cwd` to start a new shell in an existing directory.
