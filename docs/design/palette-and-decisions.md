# Palette entries and decision surfaces

The commands the palette lists by default and every question that asks a person to decide before
something happens, so a reviewer can check names, defaults and keys in one place (#145). Three
tests keep it honest: Core's `action_presentation` test fails when a primary command is missing
here or a row is not a primary command (titles and ids); Term's `palette_rows` test fails when a
"Default shortcut" cell differs from the window's built-in key table; and Term's
`decision_keys_tests` fails when this table and the cards that test file walks or lists differ.
A card added in code is not found automatically: add it to that test file and here.

## Palette entries

The palette's default list: every `primary` command of `crates/seyal-core/src/action_catalogue.toml`
and each variant it defines. Aliases are the catalogue's `keywords`; a user adds more under
`[actions."<id>"]`. Shortcuts are the window's built-in keys (macOS / other platforms); a user's
own binding wins. Advanced commands (found only by typing; no switch, Tab opens a row's choices and nothing else), actions the catalogue does not list, and the rows only the window runs (tabs, appearance presets,
**Settings…**, **Keyboard Shortcuts…**) are not listed. With nothing typed the palette lists
**Favorites** (`palette.favorites`, toggled with `palette.favorite_key`, default Ctrl+D, shown on the palette's bottom line), then
**Recent**, then these commands. A highlighted row's own actions (saved layout, agent, tab) are in its **⌘K** menu (`palette.actions_key`), not in this list: Delete Saved Layout and Show Changes are menu items, and their typed actions stay for CLI and MCP.

| Title | Group | Aliases | Default shortcut | Id (developers) |
| --- | --- | --- | --- | --- |
| Split Pane | Panes | divide pane, side by side | ⌘D / Ctrl+Shift+D | `pane.split` |
| Split Pane Down | Panes | — | ⇧⌘D / Ctrl+Shift+E | `pane.split#Split Pane Down` |
| Close Pane | Panes | — | ⌘W / Ctrl+Shift+W | `pane.close` |
| Close Other Panes | Panes | — | — | `pane.close_others` |
| Recently Closed | Panes | recover, undo close, restore, bring back, history | — | `closed.list` |
| Reopen Last Closed | Panes | recover, undo close, restore pane, bring back | ⇧⌘T / Ctrl+Alt+Shift+T | `closed.reopen_last` |
| Undo | Workspaces | — | ⌘Z / Ctrl+Shift+Z | `edit.undo` |
| Redo | Workspaces | — | ⇧⌘Z / Ctrl+Alt+Shift+Z | `edit.redo` |
| Zoom Pane | Panes | — | ⇧⌘↵ / Ctrl+Shift+Enter | `pane.zoom_toggle` |
| Pop Out Pane | Panes | — | ⌥⌘O / Ctrl+Alt+O | `pane.float_toggle` |
| Arrange Panes | Layout | — | — | `keys.mode` |
| Balance Panes | Panes | — | — | `pane.balance` |
| Rotate Split | Panes | — | — | `pane.rotate_split` |
| Move Pane to New Tab | Panes | — | — | `pane.break_out` |
| Rename Pane… | Panes | name pane, retitle | — | `pane.title` |
| Set Pane Objective… | Panes | context, assignment, task | — | `pane.objective.set` |
| Next Pane | Navigation | — | — | `pane.cycle` |
| Last Pane | Navigation | — | — | `pane.focus_previous` |
| New Tab | Tabs | — | ⌘T / Ctrl+Shift+T | `tab.create` |
| Close Tab | Tabs | — | — | `tab.close` |
| Close Other Tabs | Tabs | — | — | `tab.close_others` |
| Rename Tab… | Tabs | name tab, retitle | — | `tab.rename` |
| Next Tab / Previous Tab | Navigation | — | — | `tab.navigate` |
| Last Tab | Navigation | — | — | `tab.history` |
| Type in All Panes | Tabs | — | ⌥⌘I / Ctrl+Alt+Shift+I | `tab.broadcast` |
| New Workspace | Workspaces | — | ⇧⌘N / Ctrl+Shift+N | `workspace.create` |
| Close Workspace | Workspaces | — | — | `workspace.close` |
| Rename Workspace… | Workspaces | name workspace, retitle | — | `workspace.rename` |
| Workspace Settings… | Workspaces | — | — | `workspace.defaults` |
| Layout: Main and Stack | Layout | — | — | `layout.master_stack` |
| Layout: Columns | Layout | — | — | `layout.columns` |
| Save Layout… | Layout | — | — | `layout.template.save` |
| Open Saved Layout… | Layout | — | — | `layout.template.load` |
| Find in Terminal | Terminal | search, look for, search in terminal | ⌘F / Ctrl+Shift+F | `session.find` |
| Clear Terminal | Terminal | — | — | `session.clear` |
| Reset Terminal | Terminal | — | — | `session.reset` |
| Previous / Next Prompt | Terminal | — | — | `session.prompt_jump` |
| Previous Prompt | Terminal | — | ⇧⌘↑ / Ctrl+Alt+Shift+PageUp | `session.prompt_jump#Previous Prompt` |
| Next Prompt | Terminal | — | ⇧⌘↓ / Ctrl+Alt+Shift+PageDown | `session.prompt_jump#Next Prompt` |
| Insert File Path… | Terminal | — | — | `session.insert_path` |
| Search All Panes… | Navigation | find, look for, search everywhere | — | `session.search` |
| Select Text with Keyboard | Terminal | — | — | `copymode.enter` |
| Larger / Smaller Text | Appearance | — | ⌘= / Ctrl+Shift+= | `font.adjust` |
| New Agent Task… | Agents | start agent, launch agent, ai, coding agent, assistant, run agent, task | ⌥⌘N / none | `agent.start` |
| Stop Agent | Agents | — | — | `agent.close` |
| Interrupt Agent | Agents | — | — | `agent.interrupt` |
| Go to Agent That Needs You | Agents | — | ⌘J / Ctrl+Shift+J | `attention.jump` |
| Show / Hide Panel | View | — | — | `panel.toggle` |
| Connections | Connections | ssh, host, server, remote, kubernetes, quick connect | ⇧⌘K / Ctrl+Shift+K | `connections.show` |
| Manage Connections | Connections | — | ⌥⇧⌘K / Ctrl+Alt+Shift+K | `connections.show#Manage Connections` |
| Reset Settings… | Settings | preferences, options, defaults | — | `settings.reset` |
| Keep Mac Awake | Settings | — | — | `power.keep_awake` |
| Choose Terminal Theme… | Appearance | — | — | `theme.apply` |
| Import Terminal Theme… | Appearance | — | — | `theme.import` |
| Change Keyboard Shortcut… | Settings | — | — | `keys.bind` |
| Reload Configuration File | Settings | — | — | `config.reload` |
| Check for Updates | Help | — | — | `update.check` |
| Help | Help | — | — | `help` |

## Decision surfaces

Each card opens with the focus on its safe answer, except Stop all (the person asked to stop
everything) and an agent's question (Send answers it; Esc sets it aside). Esc never changes anything. Only two cards ask for typed text, and only because
what they remove cannot be recovered.

| Surface | Trigger | Buttons | First focus | Typed text | Keyboard test |
| --- | --- | --- | --- | --- | --- |
| Close pane | Closing a pane whose program is running | Cancel, Close (Close Workspace for a workspace's last pane) | Cancel | No: routine yes/no | `cancel_audit_tests` |
| Close tab | Closing a tab with a running program | Cancel, Close | Cancel | No: routine yes/no | `cancel_audit_tests` |
| Close workspace | Closing a workspace with running programs | Cancel, Close | Cancel | No: routine yes/no | `cancel_audit_tests` |
| Close window | Closing the window while programs run | Keep running in background, Stop everything, Settings, Cancel | Keep running | No: routine choice | `quit_tests`, `cancel_audit_tests` |
| Quit | Quitting while programs run | Keep running in background, Stop everything, Settings, Cancel | Keep running | No: routine choice | `quit_tests`, `cancel_audit_tests` |
| Stop all | **Stop All** with programs running | Keep running in background, Stop everything, Settings, Cancel | Stop (the person asked to stop everything); Enter accepts | No | `decision_keys_tests` |
| Confirm an action | Any other action the registry marks as needing confirmation | Cancel, the action's verb | Cancel; Tab then Enter accepts | No | `decision_keys_tests` |
| Resume a program after restart | Startup with a resumable program (`core.restore_card`) | Cancel, Resume | Cancel; Tab then Enter accepts | No | `decision_keys_tests` |
| Remove a worktree with changes | Removing a worktree that has uncommitted files | Cancel, Remove | Cancel; Tab, Enter and a click do nothing until the name matches | Yes: the worktree name, because uncommitted work is lost for good | `decision_keys_tests`, `confirm_flow_tests` |
| Delete stored data | **Delete…** of stored history or records | Cancel, Delete | Cancel; Delete only once the word matches | Yes: `delete`, because no copy is kept | `confirm_flow_tests` |
| Paste that needs a check | Pasting several lines or control characters without bracketed paste | Cancel, Paste | Cancel; Tab then Enter pastes, Y pastes | No | `decision_keys_tests`, `key_tests` |
| Agent approval | An agent asks to run an approval-gated action | Deny, Allow | Deny; Esc sets it aside unanswered | No | `request_ui_tests` |
| Agent question | An agent asks a question (pick, text or several) | Open pane (when it has one), Not now, Send | Send; Esc sets it aside unanswered | Only as the answer itself | `request_ui_tests` |

The questions of Quick Connect and the Connections view are the **Confirm an action** card (the
safe button has the focus, Tab then Enter accepts, Esc cancels). They are listed here so their safe
answers are on record; they have no rows of their own above.

- **Stop remembering typed hosts** (turning the switch off in Connections): **Keep Them** (default),
  **Remove All**.
- **Remove a protected label from hosts** (a group or label change): **Cancel** (default),
  **Remove Label**.
- **Forward your ssh agent to a host**: **Cancel** (default), **Forward Agent**.
- **Remove a host**: **Cancel** (default), **Remove Host**. It waits until the host's panes are
  closed.
- **Stop an agent's access** (Agent Access): **Cancel** (default), **Stop Access**.

**Install Key** is a card of its own inside Connections, not the card above: it shows the command and
the key fingerprint, opens with **Cancel** focused, and only **Run in a Pane** runs it. Esc cancels.
