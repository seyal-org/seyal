---
title: "Keyboard shortcuts"
description: "Find the default shortcuts and inspect your effective bindings."
---

These are the macOS defaults. Linux keys are in the [complete keyboard reference](https://github.com/seyal-org/seyal/blob/main/docs/term-keys.md).

## Windows, tabs and panes

| Task | macOS default |
| --- | --- |
| New workspace | Cmd+Shift+N |
| New tab | Cmd+T |
| [New Agent Task](/agents/) (no default on Linux) | Cmd+Option+N |
| Go to tab 1–9 | Cmd+1 to Cmd+9 |
| Next / previous tab | Cmd+Shift+] / Cmd+Shift+[ |
| Go to the workspace in quick slot 1–9 | Cmd+Option+1 to Cmd+Option+9 |
| List all tabs | Cmd+Shift+S |
| Split right / down | Cmd+D / Cmd+Shift+D |
| Next / previous pane | Cmd+] / Cmd+[ |
| Focus the pane to the left / right | Cmd+Option+Left / Cmd+Option+Right |
| Focus the pane above / below (**Not in release 1.0.0**) | Cmd+Option+Up / Cmd+Option+Down |
| Zoom the pane, or restore the split | Cmd+Z in 1.0.0. Cmd+Shift+Return (**Not in release 1.0.0**) |
| Undo / redo a Seyal edit (**Not in release 1.0.0**) | Cmd+Z / Cmd+Shift+Z |
| Move the pane: new tab, beside a pane, another tab or a new workspace (**Not in release 1.0.0**) | Cmd+I |
| [Choose Layout…](/terminal/layout/#choose-a-layout-scheme) (**Not in release 1.0.0**) | Cmd+Shift+L |
| Close the pane | Cmd+W |
| Full screen | Ctrl+Cmd+F or F11 |
| Pop the focused pane out to float, or back in | Cmd+Option+O |
| Open the action palette | Cmd+Shift+P |
| Open Settings (Ctrl+, on Linux) | Cmd+, |
| Switch the sidebar between full and rail | Cmd+Backslash |
| Show or hide the sidebar | Cmd+Option+Backslash |
| Open or close the notifications inbox | Cmd+Shift+B |
| Open or close [Quick Connect](/terminal/connecting-machines/#see-your-connections) | Cmd+Shift+K |
| Open or close the [Connections view](/terminal/connecting-machines/#the-connections-view) | Cmd+Option+Shift+K |
| Open or close the right panel’s Activity view | Cmd+Option+0 |
| **Not in release 1.0.0.** Step between the views of a run in Activity (Summary, Timeline, Changes, Reply, Tasks) | Left and Right. In Reply and Changes, which use those keys themselves, Option+Left and Option+Right (Alt on Linux). |
| [Reopen the last closed pane or tab](/terminal/session-state/) | Cmd+Shift+T. Cmd+P is also available in 1.0.0. |
| [Quit Seyal](/terminal/session-state/). With the default `quit.behavior = "ask"`, idle shells keep running and Seyal asks what to do when work is active. | Cmd+Q |
| Rename the pane / tab / workspace | Ctrl+Shift+F2 / Ctrl+Shift+F3 / Ctrl+Shift+F4 |
| Show changes / files | Cmd+Shift+G / Cmd+Shift+O |
| Jump to the next blocked agent or pane with a pending request | Cmd+J |
| Dismiss the newest pop-up | Cmd+Shift+Backspace |
| Open pending requests | Cmd+Shift+A |

**Not in release 1.0.0**. A shortcut you set stays bound to your chosen action when a default changes. Outside a text field, **Cmd+Z** undoes the latest Seyal edit, which can include closing a pane or tab. Use **Cmd+Shift+T** to go straight to the most recently closed item.

On Linux, undo and redo use **Ctrl+Shift+Z** and **Ctrl+Alt+Shift+Z**. **Ctrl+Shift+Enter** goes to the terminal program. Choose **Zoom Pane** from the palette or assign it a shortcut. Reopen with **Ctrl+Alt+Shift+T** and toggle **Type in All Panes** with **Ctrl+Alt+Shift+I**. Focus the pane above or below with **Ctrl+Alt+Shift+Up/Down** and jump between prompts with **Ctrl+Alt+Shift+Page Up/Page Down**. **Ctrl+Shift+T** opens a tab, **Ctrl+Shift+I** opens the move list (**Not in release 1.0.0**) and **Ctrl+Shift+Up/Down** scroll a line.

**Not in release 1.0.0.** On Linux, **Ctrl+Alt+Shift+L** opens the layout chooser. Use the arrow keys to preview, **Enter** to keep, **Option+Enter** or **Alt+Enter** to open in a new tab, and **Esc** to cancel.

## Search and text fields

**Not in release 1.0.0**. Click in a field or use the arrow keys to place the caret. Hold **Shift** while moving to select text. Use **Cmd+Z** to undo an edit and **Cmd+Shift+Z** to redo it (**Ctrl+Z** and **Ctrl+Shift+Z** on Linux).

## Terminal

| Task | macOS default |
| --- | --- |
| Copy / paste | Cmd+C / Cmd+V |
| Copy the output of the chosen or last command (**Not in release 1.0.0**) | Cmd+Shift+C (with text selected, it copies the selection as before) |
| Copy the command and its output (**Not in release 1.0.0**) | Cmd+Option+Shift+C |
| Give the selection, or the chosen or last command's output, to an agent (**Not in release 1.0.0**) | No key. Choose **Edit > Give to Agent…** or right-click the terminal |
| [Search terminal scrollback](/terminal/terminal-output/#find-text-in-a-pane) | Cmd+F |
| Search all panes by name | Cmd+/ |
| [Select text with the keyboard](/terminal/terminal-output/#select-text-with-the-keyboard) | Cmd+Y |
| [List visible links, paths and hashes](/terminal/terminal-output/#pick-a-link-path-or-hash) | Cmd+Shift+H |
| Previous / next prompt | Cmd+Option+Up / Cmd+Option+Down in 1.0.0. Cmd+Shift+Up / Cmd+Shift+Down (**Not in release 1.0.0**) |
| Scroll one line | Cmd+Up / Cmd+Down |
| Scroll one page | Shift+Page Up / Shift+Page Down |
| Scroll to the top / bottom | Shift+Home / Shift+End |
| Larger / smaller / default text size | Cmd+= / Cmd+- / Cmd+0. **Not in release 1.0.0:** the sidebar, lists, menus and cards grow with the terminal text, up to twice their size. Smaller text shrinks only the terminal, and other text never goes below 12 points. A text size you saved before updating does not change the window by itself |
| [Type in all panes of the tab](/terminal/terminal-output/#type-into-several-panes-at-once) | Cmd+Option+I |
| Start / end of the command line | Cmd+Left / Cmd+Right |
| Back / forward one word | Option+Left / Option+Right |
| Delete to the start of the line / delete the previous word | Cmd+Backspace / Option+Backspace |

**Not in release 1.0.0**. Choose **Arrange Panes** in the palette or the macOS **View** menu. Pause for half a second to see the keys for moving focus, splitting, and expanding a pane. Press **Esc** or **Tab** to finish.

Use the palette for actions such as resizing or choosing a layout. See [moving a running terminal](/terminal/layout/#move-a-running-terminal) to move a pane to another tab.

**Not in release 1.0.0.** With nothing typed, the palette first lists up to five commands that suit where you are, under a heading such as **For this shell**, **For this agent**, **For this server** or the name of the cluster. A command that cannot run there is not listed. A command that needs a saved host or a Kubernetes context takes it from the focused pane (or the host selected in Connections), and the heading names it. Return by habit never runs something at once: the row that starts selected is the first one that opens a form, a list or a view, or goes to a tab. Favorites, Recent and Tabs follow as before. **Esc** from a choice or a form returns to the same list, text and row. While you move through **Terminal Theme**, each theme is shown in the terminal; **Esc** puts back the one you had, and so does closing the window, quitting or a theme that cannot be applied. A button names what it will do, for example **Hand Over to api**.

Hold **Cmd** on macOS or **Ctrl+Shift** elsewhere for about half a second. Badges appear on visible tabs 1–9 of the active workspace, workspaces with quick slots, and the Sidebar, Changes, Notifications and New Tab controls when shown. Press another key, click, or switch away to hide them. Turn them off with `ui.shortcut_hints`.

## Navigate and copy

Click a pane to focus it. Drag to select text, then press **Cmd+C**. When a terminal program captures the mouse, hold **Shift** while selecting. **Cmd+F** searches scrollback. Use **Enter** or **Shift+Enter** to move between matches and **Esc** to close search.

Click once in the text area to clear a Seyal drag selection, including when you click where the drag began. When the terminal program handles the mouse, a plain left click clears Seyal’s highlight in that pane and still reaches the program. Holding **Shift** while dragging also works when no program has the mouse: it extends the last selection. If there is nothing to extend, it starts one (**Not in release 1.0.0**).

On macOS, **Settings → Terminal → Use Option as Alt** makes Option send Alt while a terminal pane has keyboard focus. Text fields such as the command palette still use macOS character composition. The setting takes effect while the window is open. (**Not in release 1.0.0**.)

## Comment on a diff

**Not in release 1.0.0**. These keys work only while the Changes panel has the keyboard: open it with its shortcut and press an arrow key. In the file list, **Up**/**Down** choose, **Return** opens the file, **O** opens its diff in a new pane. In an open file, **[** and **]** step through files, **Up**/**Down** and **PageUp**/**PageDown** scroll, and **Esc** or **Left** goes back. Press **M** for a line cursor, then **Up**/**Down** (with **Shift** for a range), **Return** to comment, **L** for the list of comments, **S** to send, **W** for the wide view, **R** to undo the change under the cursor, **Z** to put it back, and **M** or **Esc** to leave. In the comment list, **Return** goes to the comment, **E** edits, **Space** resolves or reopens, **Delete** twice removes, and **Esc** or **L** goes back. In the comment box and the send sheet, text is edited as in any text box, **Cmd+Return** (**Ctrl+Return**) adds or sends, and **Esc** closes. In the wide view (also **Review Changes** in the palette): **Up**/**Down** (**Shift** to extend), **Left**/**Right** for the side, **Return** comment, **E** edit, **Space** resolve, **Delete** twice, **L** next comment, **[** and **]** file, **S** send, **U** Unified/Side by side, **V** All changes/New since I sent, **R** undo, **Z** put back, **Esc** clear the selection or close. See [comment on a diff](/terminal/git-review/#comment-on-a-diff-and-send-it-to-an-agent).

## Edit text in a form

**Not in release 1.0.0**. The text boxes in a form, such as a review comment, a new agent's task or a port forward, edit like other text boxes. Click to place the caret, drag or **Shift**-click to select, double-click for a word and triple-click for a line. The wheel scrolls a long multiline box.

| Task | macOS | Linux |
| --- | --- | --- |
| Move by word | Option+Left / Right | Ctrl+Left / Right |
| Start / end of line | Cmd+Left / Right, Home / End | Home / End |
| Start / end of text | Cmd+Up / Down | Ctrl+Home / End |
| Delete a word | Option+Backspace / Delete | Ctrl+Backspace / Delete |
| Delete to the line start | Cmd+Backspace | |
| Select all, copy, cut, paste | Cmd+A / C / X / V | Ctrl+A / C / X / V |
| Undo / redo | Cmd+Z / Cmd+Shift+Z | Ctrl+Z / Ctrl+Shift+Z or Ctrl+Y |
| Paste, copy, cut with Insert and Delete (**Not in release 1.0.0**) | | Shift+Insert / Ctrl+Insert / Shift+Delete |
| Run the form from a multiline box | Cmd+Return | Ctrl+Enter |

Add **Shift** to a movement to select. On macOS, **Ctrl+A**, **E**, **F**, **B**, **N**, **P**, **D**, **H** and **K** work as in other macOS text boxes. In a multiline box, **Return** adds a line, **Up** and **Down** move between lines and **Tab** goes to the next control.

**Not in release 1.0.0**. In the command palette, Settings search, Find in Terminal, Quick Connect and Connections search, click a position to place the caret. Use the editing keys above to move within the text and replace a selection. Long text scrolls as the caret moves. Spaces stay where you type them, and input methods show composing text in the field.

**Not in release 1.0.0**. When shell integration reports a prompt, **Shift+Return** and **Ctrl+Return** submit the line like **Return**. The same keys work on continuation lines. **Option+Return** keeps its terminal key sequence, so the shell can use its own binding, such as inserting a newline in zsh. A foreground program that requests modified Return receives its requested key sequence.

**Not in release 1.0.0**. The comment box and the send sheet's message edit the same way. In them and in form boxes, holding a key repeats typing, new lines, undo and redo, movement and delete, but never sends or presses a button. An input method shows its candidates at the text caret. The wheel over a comment longer than its box scrolls the comment, and at its end the diff. On Linux, **Alt** with a letter types nothing; **AltGr** characters type as usual.

## Use the command palette

Press **Cmd+Shift+P** or click **Jump to anything** when shown in the title bar. The equivalent **Search** icon is **not in release 1.0.0**. Type what you want to do, such as “split”, “new tab” or “find”. **Actions** groups the main commands in the results. Commands can show shortcuts or explain why they are unavailable, and the empty search can show **Recent** or **Popular** commands.

**Not in release 1.0.0.** Commands with the words you typed in their titles appear first. Search also finds commands by their descriptions, alternate names and partial text. Search for “undo” to see **Undo**, **Reopen Last Closed**, then **Recently Closed**.

- Move with the arrow keys and press **Enter** to select a command. Press **Esc** to close.
- With nothing typed, the palette shows tabs from every workspace under **Tabs**, above the command suggestions. Typing a workspace, folder or program name finds tabs too. Press **Enter** to switch to the selected tab.
- Press **Tab** on a command that is a single choice, such as a saved layout, to open its choices; on any other row Tab does nothing. Advanced commands appear when you type. A last row such as "12 more commands" loads the next page.
- You can type everyday words as well as command names: "ssh", "preferences" or "undo close" find **Connections**, **Reset Settings…** or the last closed pane. The words "start agent", "launch agent" and "ai" find **New Agent Task…**. Add your own words to a command with `keywords` under `[actions."<id>"]` in your config file. A command whose shortcut does something else in another context says so under its name. Choose **Keyboard Shortcuts…** to open **Settings > Shortcuts**, which lists every key (the **?** key still shows the quick list, where each key that clashes is marked and the bottom line counts the clashes). When your config file or saved shortcuts ask for a key that cannot be used, that bottom line and **Settings > Shortcuts** say which one and why. In the Close Tab confirmation, **Esc** or **Enter** on the default button cancels and **Tab** then **Enter** closes the tab.
- **Not in release 1.0.0**. Search for “recover” to open **Recently Closed**, or “undo close” to run **Reopen Last Closed**.
- Press **Cmd+K** (**Ctrl+K** on Linux) on a highlighted row to list everything that row can do, in the same list: for a saved layout **Replace This Tab** and **Delete Layout**, for an agent **Go to Agent**, **Show Changes** and **Stop Agent**, for a tab **Rename Tab**, **Move into Another Tab…** and **Close Tab** (a pane and a workspace list the same items as their right-click menus). The search box shows whose actions these are, **Up** and **Down** move, **Enter** runs the highlighted one on that row (no name to type) and **Esc** returns to the row. An action that removes something asks first, except **Delete Layout**, which does not ask and offers **Undo** in the notice. **Move into Another Tab…** and **Move Pane…** ask where to before anything moves. **Show Changes** opens the changed files of that agent's pane, not the focused one. The key only works while the palette or one of its lists has the keyboard; in a terminal pane **Cmd+K** and **Ctrl+K** go to the terminal as before. The palette's bottom line shows the key while the highlighted row has actions. Change it with `palette.actions_key`.
- Press **Ctrl+D** on a command to add it to **Favorites**, which the palette lists first when nothing is typed, above **Recent**. Press **Ctrl+D** again to remove it. The palette's bottom line shows this key while a command is selected. Favorites are kept in `palette.favorites` and survive a restart; change the key with `palette.favorite_key`.
- **New Agent Task…** appears in the main list. Search for **Pass This Task to Another Agent…** (or “hand off”) to give a task to an existing agent. To review a handoff to a different folder, open the source agent’s [pane menu](/agents/coordination/#review-a-handoff-to-another-folder). Scripts can use `agent.start` and `agent.handover`.
- **New Tab**, **Split Pane** and **Split Pane Down** run at once.
- To close the focused pane, use **Cmd+W**, or choose **Close Pane** in the palette. See the [pane confirmation rules](/terminal/session-state/#confirm-a-pane-tab-or-workspace-close).
- A command that needs exactly one choice of something Seyal knows (a saved layout, an agent, or one of a few options) shows the choices right in the palette instead of opening a form. The command's name stays at the start of the search box as a token, such as **Open Saved Layout ›**, and what you type filters the choices. **Up** and **Down** move, **Enter** chooses and runs, and **Tab** on a command that works this way opens its choices as **Enter** does. The choice that fits where you are, such as the agent in the focused pane, starts selected. A choice that cannot be used right now stays in the list, dimmed, with the reason under it, and does nothing. With nothing to choose, the list says so, for example "No saved layouts yet". **Esc**, or **Backspace** with nothing typed, goes back to the command list, and **Esc** there closes the palette. Screen readers announce the token, for example "Open Saved Layout, choosing a saved layout", and then each choice.
- A command with more than one value to give opens a form with several fields. **Tab** moves between controls. Press **Enter** to submit or use a focused button. **Esc** returns to the list when you opened the form from it.
- In **New Agent Task**, enter a task, select an installed profile and review the folder. In a Git repository, Seyal proposes a new branch and worktree. Choose **This folder** to stay in the current checkout. Profiles without approval modes start with their own defaults. The window tells you when the task is waiting for a ready agent. Check the [prompt receipt](/agents/#start-an-agent) before sending it again.
- **Enter** starts the agent in a new tab. **Option-Enter** opens it beside the current pane. **Esc** closes the form and keeps the draft. A profile with no approval choices uses the agent’s defaults. A mode that skips prompts requires an extra confirmation for this task. If the prompt is queued, check that the agent is signed in and ready before assuming work has started.

**Not in release 1.0.0.** If a command has moved, search for its old name to see where to find it. For example, **Choose Split Style…** leads to **Settings → Workspaces → Splits**. These notices are available for one release. Existing Favorites, Recent entries, shortcuts and action names still run their commands. **Change Setting…** lets you filter common choices in the palette. Try “cursor shape”, then choose **Block**, **Bar** or **Underline**. Choose **Enter Setting and Value…** to use the form for another setting, or **Open Settings** to browse the full controls. Configured `[actions]` forms and parameters take precedence. **Record Pane** offers Start or Stop for the focused pane. **Start Recording Pane** and **Stop Recording Pane** still run independently.

**Not in release 1.0.0.** In **Change Keyboard Shortcut…**, enter a key chord and a command ID, such as `pane.title`, to assign a shortcut from the palette. A command can receive a shortcut even if it has never had one.

Search for **Sidebar**, **Appearance**, **Palette**, or **Pane Headers** to change the corresponding [layout](/terminal/layout/) or [appearance](/configure/configuration/#change-the-theme) setting.

The Keymap uses palette titles with keys on the right. Search Panes lists all panes before you type.

## Inspect and customize

**Not in release 1.0.0**. In **Settings > Shortcuts**, focus **Press a key to find what it does** and press **Enter**. Press the shortcut to see its action, or **Not used**. On macOS, the system shortcuts listed below the control show **Taken by macOS** because macOS handles those chords before Seyal receives them. Press **Esc** to stop looking up keys or **Tab** to move to the next control.

**Not in release 1.0.0**. To move a binding, choose its displayed shortcut under **Settings > Shortcuts** and press a free chord. If the chord is taken, Seyal names what already uses it. This also lets you move **Find in Terminal** to another key.

**Not in release 1.0.0**. After upgrading, **What’s New** lists shortcut changes in the notification area when you pause and finish composing text. It identifies bindings you already set. Typing again or dismissing it closes the notice for good. Close notices show your shortcut for reopening, including key sequences. Pane-header tooltips, the command palette, and the macOS menu bar also show effective shortcuts where available. Focus a pane to use its header shortcuts.

**Not in release 1.0.0**. During startup, new or reassigned shortcuts since 1.0.0 wait for your saved bindings to load. The other built-in shortcuts are available as soon as the window opens.

Choose **Keyboard Shortcuts…** in the palette (**Cmd+Shift+P**) to see the effective bindings. Prefix sequences such as **Ctrl+B**, then **C**, are not installed by default. To add them, choose **Prefix** under **Settings → Shortcuts → Shortcut style**. In release 1.0.0, you can also find this by searching the palette for **Keyboard Shortcut Style…**. It installs sequences for the first configured prefix and replaces any previous preset, including Modal. Add explicit bindings for any additional prefixes you still use. See [configuration](/configure/configuration/) to override a binding and the [full keyboard reference](https://github.com/seyal-org/seyal/blob/main/docs/term-keys.md) for other defaults and platform differences.

### The prefix

**Not in release 1.0.0.** Press the prefix (**Ctrl+B** unless you changed it), let go, then press the next key. Seyal waits for that key for as long as you like; **Esc** cancels. Set `keys.sequence_timeout_ms` in the config file only if you want a wait that ends by itself (it was 0.9 seconds in 1.0.0; the default 0 waits for the next key). After half a second Seyal lists the keys that can follow. A key with nothing bound after the prefix is not typed into the shell: the window says it is not bound. Press the prefix twice to send it to the program. The wait ends without a key when you click, paste, type with an input method, leave the window, open a card or a list, or change pane or tab; the next letter is then an ordinary letter. Holding a key that is not bound types nothing either. A shortcut on F1 to F12 that an earlier build saved but never delivered now runs, so it takes that key from the program in the pane.

The prefix can be any key with **Ctrl**, **Option** or **Cmd**. It goes to the program, not to Seyal, when the program in front in the pane is **tmux** on this Mac. The list of such programs is `keys.prefix_programs` (default `tmux`); the pane is counted by the program in front of it, which Seyal can see on this Mac but not on a server. In a pane on a server Seyal cannot see what runs, so a switch decides: **In panes on a server, send the prefix to the server** (`keys.prefix_on_server`, off by default, and part of **Bring your keys**).

**Not in release 1.0.0.** New users who choose **Prefix** under **Shortcut style** get the keys tmux users expect: **%** and **"** split, **C** a new tab, **&** closes the tab, **D** closes the window and keeps the work running, **!** moves the pane to a tab of its own, **Space** chooses a layout, **?** lists the keys, **Z** zooms, **N**/**P** step through tabs, **1** to **9** pick a tab, **,** renames it. Anyone who already has the prefix style keeps the keys they have, also when they choose it again or use **Undo** in Settings after a reset. To get the new set on purpose, run `keys.preset` with `{"name":"prefix","refresh":true}`. One **Undo** (**Cmd+Z**) puts the earlier keys back.

### Bring your keys

**Not in release 1.0.0.** Under **Settings → Shortcuts**, **Bring your keys → Choose File…** reads a tmux file or a TOML file with a `[keys]` table (for example `split_right = "prefix+%"`). Files that exist in the usual places (`~/.tmux.conf`, `~/.config/tmux/tmux.conf`) are offered; **Choose Another File…** picks any other. Nothing is read until you choose, and the file is never changed.

Seyal reads only keys. It runs nothing from the file and follows nothing: `run-shell`, `if-shell`, `source-file`, plugin lines, several commands chained with `;`, and blocks of commands are listed as left out, each with its reason. A file larger than 256 KB is not read.

Before anything changes you see the prefix and one row for each key: the key as written, what it did, what it does in Seyal, and whether it **Works**, is **In use** (a key already bound in Seyal, or one a program in the terminal uses, such as **Option+Left** moving a word) or is **Left out** with the reason. An in-use key is taken only if you press **Take it** on its row. A key from the file never goes on a **Cmd** key. **Change…** picks a different prefix; the list scrolls, and works with the keyboard alone (**Tab**, **Up**/**Down**, **Enter**, **Esc**) and with a screen reader, which hears every row.

**Use N Keys** applies exactly the plan you saw. If the file or your keys changed meanwhile, Seyal shows the new plan and changes nothing. Afterwards it says what it did and offers **Undo**; **Cmd+Z** also undoes it, as it does **Reset Keyboard Shortcuts**. The action is `keys.import`; only a person can read a file or apply a plan, never an agent or a token.

The terminal keys that count as in use are the setting `keys.terminal_keys`, a list of `chord=what it does` separated by semicolons.

