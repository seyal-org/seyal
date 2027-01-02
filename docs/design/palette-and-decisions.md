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
**Recent**, then these commands. A highlighted saved layout, agent, or tab offers its own actions in the **⌘K** menu (`palette.actions_key`). For example, the saved layout menu can delete that layout, and the agent menu can show its changes.

| Title | Group | Aliases | Default shortcut | Id (developers) |
| --- | --- | --- | --- | --- |
| Split Pane | Panes | divide pane, side by side | ⌘D / Ctrl+Shift+D | `pane.split` |
| Split Pane Down | Panes | — | ⇧⌘D / Ctrl+Shift+E | `pane.split#Split Pane Down` |
| Close Pane | Panes | — | ⌘W / Ctrl+Shift+W | `pane.close` |
| Close Other Panes | Panes | — | — | `pane.close_others` |
| Recently Closed | Panes | recover, restore, bring back, history, undo | — | `closed.list` |
| Reopen Closed Pane | Panes | recover, undo close, restore pane, bring back | — | `pane.reopen` |
| Reopen Last Closed | Panes | recover, undo close, restore pane, bring back | ⇧⌘T / Ctrl+Alt+Shift+T | `closed.reopen_last` |
| Undo | Workspaces | — | ⌘Z / Ctrl+Shift+Z | `edit.undo` |
| Redo | Workspaces | — | ⇧⌘Z / Ctrl+Alt+Shift+Z | `edit.redo` |
| Zoom Pane | Panes | — | ⇧⌘↵ / none | `pane.zoom_toggle` |
| Pop Out Pane | Panes | — | ⌥⌘O / Ctrl+Alt+O | `pane.float_toggle` |
| Arrange Panes | Layout | — | — | `keys.mode` |
| Balance Panes | Panes | — | — | `pane.balance` |
| Rotate Split | Panes | — | — | `pane.rotate_split` |
| Move Pane to New Tab | Panes | — | — | `pane.break_out` |
| Rename Pane… | Panes | name pane, retitle | — | `pane.title` |
| Note What This Pane Is For… | Panes | set pane objective, objective, context, assignment, task | — | `pane.objective.set` |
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
| Workspace Settings… | Workspaces | workspace colour, workspace color, colour, color | — | `workspace.defaults` |
| Workspace Colour… | Workspaces | workspace colour, workspace color, colour, color | — | `workspace.defaults#Workspace Colour…` |
| One Big Pane, Others Stacked | Layout | layout main and stack, main and stack, master stack | — | `layout.master_stack` |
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
| Import Terminal Theme… | Appearance | import terminal theme file, theme file | — | `theme.import` |
| Import Terminal Theme File… | Appearance | import terminal theme file, theme file | — | `theme.import#Import Terminal Theme File…` |
| Change Keyboard Shortcut… | Settings | — | — | `keys.bind` |
| Reload Configuration File | Settings | — | — | `config.reload` |
| Check for Updates | Help | — | — | `update.check` |
| Help | Help | — | — | `help` |

## Palette verdicts

This table covers the shipped action catalogue and its variants. **Make easy** retains a command
and identifies it for interaction or form work. **Stays until** identifies a command whose full window
replacement still needs the named package. **Search notice** opens the working Settings control for
one release. Favorites and Recent still run the action, as do explicit action configurations.
**Hidden** is the existing automation-only placement. The window also offers **Record Pane** in search.
It uses the focused pane’s recording state and has its own identity, separate from the two typed
recording commands. Settings and Keyboard Shortcuts are local window entries. Tabs, agents and
appearance presets are generated from the current window.

| Command | Verdict | Palette | Destination | Id |
| --- | --- | --- | --- | --- |
| Split Pane | Keep | Default | — | `pane.split` |
| Split Pane Down | Keep | Default | — | `pane.split#Split Pane Down` |
| Split Pane Automatically | Stays until P12 | Search | — | `pane.split_auto` |
| Close Pane | Keep | Default | — | `pane.close` |
| Close Other Panes | Keep | Default | — | `pane.close_others` |
| End Pane's Process | Make easy | Search | — | `pane.terminate` |
| Configure Pane Recovery | Keep | Search | — | `resume.recovery` |
| Recently Closed | Keep | Default | — | `closed.list` |
| Reopen Last Closed | Keep | Default | — | `closed.reopen_last` |
| Undo | Keep | Default | — | `edit.undo` |
| Redo | Keep | Default | — | `edit.redo` |
| Reopen Closed Pane | Keep | Default | — | `pane.reopen` |
| Zoom Pane | Keep | Default | — | `pane.zoom_toggle` |
| Pop Out Pane | Keep | Default | — | `pane.float_toggle` |
| Pop Out Pane (Set) | Agent-only | Hidden | — | `pane.float` |
| Dock Floating Pane | Agent-only | Hidden | — | `pane.dock` |
| Close Window, Keep Work | Agent-only | Hidden | — | `window.close` |
| Show Keyboard Shortcuts | Agent-only | Hidden | — | `help.keys` |
| Move or Resize Floating Pane | Agent-only | Hidden | — | `pane.float_rect` |
| Zoom Pane (Set) | Agent-only | Hidden | — | `pane.zoom` |
| Balance Panes | Keep | Default | — | `pane.balance` |
| Rotate Split | Keep | Default | — | `pane.rotate_split` |
| Swap Panes | Stays until P11 | Search | — | `pane.swap` |
| Move Pane… | Make easy | Search | — | `pane.move` |
| Move Pane to New Tab | Keep | Default | — | `pane.break_out` |
| Reorder Pane | Make easy | Search | — | `pane.reorder` |
| Resize Pane… | Make easy | Search | — | `pane.resize` |
| Resize Pane to Percentage… | Make easy | Search | — | `pane.resize_percent` |
| Resize Pane by Columns/Rows | Agent-only | Hidden | — | `pane.resize_cells` |
| Resize Pane Edge | Agent-only | Hidden | — | `pane.resize_edge` |
| Nudge Divider | Agent-only | Hidden | — | `pane.nudge` |
| Rename Pane… | Keep | Default | — | `pane.title` |
| Show What This Pane Is For | Keep | Search | — | `pane.objective.get` |
| Note What This Pane Is For… | Keep | Default | — | `pane.objective.set` |
| Clear What This Pane Is For | Keep | Search | — | `pane.objective.clear` |
| Change Pane Icon… | Stays until P10 | Search | — | `pane.icon` |
| Focus Pane Left/Right/Up/Down | Keep | Search | — | `pane.focus_directional` |
| Focus Pane Down | Keep | Search | — | `pane.focus_directional#Focus Pane Down` |
| Focus Pane Left | Keep | Search | — | `pane.focus_directional#Focus Pane Left` |
| Focus Pane Right | Keep | Search | — | `pane.focus_directional#Focus Pane Right` |
| Focus Pane Up | Keep | Search | — | `pane.focus_directional#Focus Pane Up` |
| Next Pane | Keep | Default | — | `pane.cycle` |
| Last Pane | Keep | Default | — | `pane.focus_previous` |
| Focus Pane | Agent-only | Hidden | — | `pane.focus` |
| Reveal Pane | Agent-only | Hidden | — | `pane.reveal` |
| Select Several Panes | Make easy | Search | — | `pane.multifocus` |
| Send Text to All Panes… | Stays until P20 stage 2 | Search | — | `pane.broadcast_text` |
| New Pane | Agent-only | Hidden | — | `pane.new` |
| Start Fresh Shell in Pane | Make easy | Search | — | `pane.restore` |
| Detach Pane | Keep | Search | — | `pane.detach` |
| Attach Session to Pane | Keep | Search | — | `pane.attach` |
| Re-tile Pane | Agent-only | Hidden | — | `pane.retile` |
| Show Pane History | Keep | Search | — | `pane.timeline` |
| Clear Pane History | Stays until P17 | Search | — | `pane.timeline_clear` |
| Preselect Next Split Direction | Agent-only | Hidden | — | `pane.split_preselect` |
| New Tab | Keep | Default | — | `tab.create` |
| Close Tab | Keep | Default | — | `tab.close` |
| Close Other Tabs | Keep | Default | — | `tab.close_others` |
| Rename Tab… | Keep | Default | — | `tab.rename` |
| Next Tab / Previous Tab | Keep | Default | — | `tab.navigate` |
| Last Tab | Keep | Default | — | `tab.history` |
| Go to Tab | Agent-only | Hidden | — | `tab.activate` |
| Go to Tab by Number | Agent-only | Hidden | — | `tab.select` |
| Move Tab… | Make easy | Search | — | `tab.reorder` |
| Move Tab to Workspace… | Make easy | Search | — | `tab.move` |
| Type in All Panes | Keep | Default | — | `tab.broadcast` |
| Keep Panes Balanced | Stays until P12 | Search | — | `tab.autobalance` |
| Set Pane Spacing for Tab… | Stays until P12 | Search | — | `tab.set_gap` |
| New Workspace | Keep | Default | — | `workspace.create` |
| Close Workspace | Keep | Default | — | `workspace.close` |
| Rename Workspace… | Keep | Default | — | `workspace.rename` |
| Workspace Settings… | Make easy | Default | — | `workspace.defaults` |
| Workspace Colour… | Make easy | Default | — | `workspace.defaults#Workspace Colour…` |
| Go to Workspace | Agent-only | Hidden | — | `workspace.activate` |
| Go to Workspace by Number | Agent-only | Hidden | — | `workspace.activate_slot` |
| Assign Workspace Number… | Stays until P10 | Search | — | `workspace.slot` |
| Collapse Workspace | Agent-only | Hidden | — | `workspace.collapse` |
| Arrange Panes | Keep | Default | — | `keys.mode` |
| Move Pane or Tab | Agent-only | Hidden | — | `layout.move` |
| Choose Layout… | Make easy | Search | — | `layout.choose` |
| One Big Pane, Others Stacked | Keep | Default | — | `layout.master_stack` |
| Layout: Columns | Keep | Default | — | `layout.columns` |
| Cycle Column Width | Keep | Search | — | `layout.columns.cycle` |
| Scroll Columns | Agent-only | Hidden | — | `layout.columns.scroll` |
| Choose Split Style… | Settings or menu | Search notice | Settings › Workspaces › Splits | `layout.scheme.set` |
| Save Layout… | Make easy | Default | — | `layout.template.save` |
| Open Saved Layout… | Make easy | Default | — | `layout.template.load` |
| Delete Saved Layout… | Agent-only | Hidden | — | `layout.template.delete` |
| Next Saved Layout | Keep | Search | — | `layout.template.cycle` |
| Find in Terminal | Keep | Default | — | `session.find` |
| Clear Terminal | Keep | Default | — | `session.clear` |
| Reset Terminal | Keep | Default | — | `session.reset` |
| Scroll | Agent-only | Hidden | — | `session.scroll` |
| Previous / Next Prompt | Keep | Default | — | `session.prompt_jump` |
| Previous Prompt | Keep | Default | — | `session.prompt_jump#Previous Prompt` |
| Next Prompt | Keep | Default | — | `session.prompt_jump#Next Prompt` |
| Insert File Path… | Make easy | Default | — | `session.insert_path` |
| Paste | Agent-only | Hidden | — | `session.paste` |
| Paste Image | Keep | Search | — | `session.paste_image` |
| Rename Session… | Stays until P10 | Search | — | `session.rename` |
| End Session | Agent-only | Hidden | — | `session.close` |
| Search All Panes… | Keep | Default | — | `session.search` |
| Select Text with Keyboard | Keep | Default | — | `copymode.enter` |
| Paste Saved Text… | Make easy | Search | — | `buffer.paste` |
| Larger / Smaller Text | Keep | Default | — | `font.adjust` |
| Clear Command History… | Stays until P20 stage 2 | Search | — | `history.clear` |
| New Agent Task… | Make easy | Default | — | `agent.start` |
| Stop Agent | Keep | Default | — | `agent.close` |
| Go to Agent | Agent-only | Hidden | — | `agent.focus` |
| Show Next Agent | Keep | Search | — | `agent.show` |
| Show Previous Agent | Keep | Search | — | `agent.show#Show Previous Agent` |
| Pass This Task to Another Agent… | Make easy | Search | — | `agent.handover` |
| Preview Hand-off | Agent-only | Hidden | — | `agent.handover.preview` |
| Interrupt Agent | Keep | Default | — | `agent.interrupt` |
| Rename Agent… | Make easy | Search | — | `agent.rename` |
| Snooze Agent Alerts… | Make easy | Search | — | `agent.snooze` |
| Go to Agent That Needs You | Keep | Default | — | `attention.jump` |
| Answer Request… | Stays until P25 | Search | — | `request.answer` |
| Let an Agent Tell Seyal What It Is Doing… | Stays until P20 stage 2 | Search | — | `hooks.install` |
| Stop an Agent Telling Seyal What It Is Doing… | Stays until P20 stage 2 | Search | — | `hooks.uninstall` |
| Show / Hide Panel | Keep | Default | — | `panel.toggle` |
| Open Diff in Pane | Make easy | Search | — | `diff.view` |
| Show Changes | Agent-only | Hidden | — | `changes.get` |
| Connections | Keep | Default | — | `connections.show` |
| Manage Connections | Keep | Default | — | `connections.show#Manage Connections` |
| Open Session | Keep | Search | — | `remote.open_session` |
| Check Host | Agent-only | Hidden | — | `host.check` |
| Rename Group… | Keep | Search | — | `host.rename_group` |
| Palette Scope Words | Agent-only | Hidden | — | `palette.scopes` |
| Add Remote Host… | Agent-only | Hidden | — | `host.add` |
| Read an SSH Address | Agent-only | Hidden | — | `host.read_address` |
| List Typed Hosts | Agent-only | Hidden | — | `host.typed_list` |
| Forget Typed Host | Agent-only | Hidden | — | `host.typed_remove` |
| Connect to an Address… | Agent-only | Hidden | — | `remote.open_typed` |
| Reconnect | Agent-only | Hidden | — | `remote.reopen_session` |
| Copy Known Hosts Path | Agent-only | Hidden | — | `host.known_hosts_path` |
| Upload to Host… | Agent-only | Hidden | — | `host.copy_to` |
| Download from Host… | Agent-only | Hidden | — | `host.copy_from` |
| Cancel Transfer | Agent-only | Hidden | — | `host.copy_cancel` |
| Connect to Host… | Agent-only | Hidden | — | `host.connect` |
| Disconnect Host | Agent-only | Hidden | — | `host.disconnect` |
| Edit Host… | Agent-only | Hidden | — | `host.edit` |
| Environment Labels | Agent-only | Hidden | — | `connections.environments` |
| Remove Host… | Agent-only | Hidden | — | `host.remove` |
| Forward a Port… | Agent-only | Hidden | — | `forward.open` |
| Stop Port Forward | Agent-only | Hidden | — | `forward.close` |
| Change Setting… | Make easy | Search | — | `settings.set` |
| Reset Settings… | Make easy | Default | — | `settings.reset` |
| All Settings | Agent-only | Hidden | — | `settings.list` |
| Show Setting | Agent-only | Hidden | — | `settings.get` |
| Keep Mac Awake | Keep | Default | — | `power.keep_awake` |
| Show Feature Packs | Agent-only | Hidden | — | `packs.list` |
| Show Device Policy | Agent-only | Hidden | — | `policy.status` |
| Show Keep Mac Awake | Agent-only | Hidden | — | `power.status` |
| Choose Terminal Theme… | Keep | Default | — | `theme.apply` |
| Import Terminal Theme… | Keep | Default | — | `theme.import` |
| Import Terminal Theme File… | Make easy | Default | — | `theme.import#Import Terminal Theme File…` |
| Preview Terminal Theme… | Stays until P20 stage 2 | Search | — | `theme.preview` |
| Undo Theme Preview | Stays until P20 stage 2 | Search | — | `theme.revert` |
| Change Keyboard Shortcut… | Make easy | Default | — | `keys.bind` |
| Remove Keyboard Shortcut… | Stays until P20 stage 2 | Search | — | `keys.unbind` |
| Reset Keyboard Shortcuts | Settings or menu | Search notice | Settings › Shortcuts › Shortcut style | `keys.reset` |
| Keyboard Shortcut Style… | Settings or menu | Search notice | Settings › Shortcuts › Shortcut style | `keys.preset` |
| Bring Your Keys… | Settings or menu | Search notice | Settings › Shortcuts › Shortcut style | `keys.import` |
| Reload Configuration File | Keep | Default | — | `config.reload` |
| Create Configuration File | Stays until P20 stage 2 | Search | — | `config.init` |
| Show Configuration File Location | Stays until P20 stage 2 | Search | — | `config.path` |
| Check Configuration File | Stays until P20 stage 2 | Search | — | `config.check` |
| Export My Data… | Stays until P20 stage 2 | Search | — | `privacy.export` |
| Delete Stored Data… | Settings or menu | Search notice | Settings › Privacy › Your data | `privacy.delete` |
| Create Diagnostics Report… | Stays until P19 | Search | — | `diagnostics.bundle` |
| Check for Updates | Keep | Default | — | `update.check` |
| Quit Seyal and End All Shells | Stays until P22 | Search | — | `core.stop` |
| Shut Down Background Service | Agent-only | Hidden | — | `core.shutdown` |
| Help | Keep | Default | — | `help` |
| Save a Restore Point | Stays until P18 | Search | — | `checkpoint.create` |
| Go Back to a Restore Point… | Make easy | Search | — | `checkpoint.restore` |
| New Worktree… | Stays until P20 stage 2 | Search | — | `worktree.create` |
| Remove Worktree… | Make easy | Search | — | `worktree.remove` |
| Open Agent Browser… | Stays until P25 | Search | — | `browser.open` |
| Start Recording Pane | Keep | Search | — | `capture.start` |
| Stop Recording Pane | Keep | Search | — | `capture.stop` |
| Allowed Folders | Agent-only | Hidden | — | `files.roots` |
| Report Handover Result | Agent-only | Hidden | — | `agent.result` |
| Screen Image | Agent-only | Hidden | — | `screen.image` |
| Resume Agent | Agent-only | Hidden | — | `resume.agent` |
| Transfer Large Data | Agent-only | Hidden | — | `bulk.transfer` |
| Orchestration Guide | Agent-only | Hidden | — | `agent.guide` |
| Give a Task to an Agent | Agent-only | Hidden | — | `agent.task` |
| Wait for Tasks | Agent-only | Hidden | — | `agent.await` |
| Read a Reply | Agent-only | Hidden | — | `agent.reply` |
| Read a Run Reply | Agent-only | Hidden | — | `run.reply` |
| Cancel a Task | Agent-only | Hidden | — | `agent.task_cancel` |
| Start a Waiting Task Now | Agent-only | Hidden | — | `agent.task_start_now` |
| Try a Failed Task Again | Agent-only | Hidden | — | `agent.task_retry` |
| List Handovers | Agent-only | Hidden | — | `agent.handovers` |
| Show Delegation | Agent-only | Hidden | — | `agent.delegation` |
| List Child Agents | Agent-only | Hidden | — | `agent.children` |
| Agent Inbox | Agent-only | Hidden | — | `agent.inbox` |
| Agent Rollup | Agent-only | Hidden | — | `agent.rollup` |
| Agent Manifest | Agent-only | Hidden | — | `agent.manifest` |
| Agent Presets | Agent-only | Hidden | — | `agent.presets` |
| Choose Whether Queued Tasks Start by Themselves… | Stays until P20 stage 2 | Search | — | `dispatch.policy` |
| Install Bridge… | Stays until P25 | Search | — | `bridge.install` |
| Import Hosts from SSH Config | Agent-only | Hidden | — | `host.import_ssh_config` |
| Export Hosts as SSH Config | Agent-only | Hidden | — | `host.export_ssh_config` |
| Kubernetes Contexts | Agent-only | Hidden | — | `kube.contexts` |
| Open Pane on Kubernetes Context… | Agent-only | Hidden | — | `kube.open_pane` |
| Pane's Kubernetes Context | Agent-only | Hidden | — | `kube.pane_context` |
| Change Pane's Kubernetes Context or Namespace… | Keep | Search | — | `kube.pane_set` |
| Label Kubernetes Context… | Agent-only | Hidden | — | `kube.label_context` |
| Save Forward Rule… | Agent-only | Hidden | — | `forward.rule_add` |
| Edit Forward Rule… | Agent-only | Hidden | — | `forward.rule_edit` |
| Remove Forward Rule… | Agent-only | Hidden | — | `forward.rule_remove` |
| Forward Rules | Agent-only | Hidden | — | `forward.rule_list` |
| Show Remote Activity | Keep | Search | — | `activity.remote_list` |
| Export Remote Activity | Agent-only | Hidden | — | `activity.remote_export` |
| SSH Keys… | Agent-only | Hidden | — | `sshkey.list` |
| Copy Public Key | Agent-only | Hidden | — | `sshkey.public_key` |
| Create SSH Key… | Agent-only | Hidden | — | `sshkey.generate` |
| Add SSH Key to Agent | Agent-only | Hidden | — | `sshkey.add_to_agent` |
| Install SSH Key on Host | Agent-only | Hidden | — | `host.install_key` |
| List Namespaces… | Agent-only | Hidden | — | `kube.namespaces` |
| List Pods… | Agent-only | Hidden | — | `kube.pods` |
| Shell in Pod… | Agent-only | Hidden | — | `kube.exec_pane` |
| Pod Logs… | Agent-only | Hidden | — | `kube.logs_pane` |
| Forward Pod Port… | Agent-only | Hidden | — | `kube.port_forward` |
| Mark Review Comments Fixed | Agent-only | Hidden | — | `review.fixed` |
| Undo a Change | Agent-only | Hidden | — | `changes.revert_hunk` |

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
