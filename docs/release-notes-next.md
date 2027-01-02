# Next release notes (draft)

Not in release 1.0.0. Where earlier notes live: the GitHub release text; this is its source. Upgrade detail: [upgrade](upgrade.md).

## What you get
- **Undo and redo** for moves, closes, renames, deleted saved layouts and settings changes. Cmd+Shift+T brings back a closed pane or tab with its shells; Recently Closed keeps them 7 days.
- **Choose a layout** from a live preview; **move a pane or tab** anywhere from one searchable list, by key, menu or drag.
- **One set of plain state words** (Needs you, Working, Waiting, Failed, On hold, Done, Lost), each with its own mark, the same in every place. A failed task no longer looks idle.
- **Short task titles** for agents; **Activity** shows agents at work, finished runs by day and a readable run story.
- **Show Changes** says which agent changed which file (Claude Code for now) and where it works.
- **Calmer notifications:** one for several questions, a Dock count equal to the bell, and `notify.show_words` to hide the words before you share your screen.
- **Connections:** plainer forward sentences, the Kubernetes context in view, labels, namespaces, switching a pane's cluster.
- **Typing:** better editing in forms; Type in All Panes asks before it starts.
- **Command results** readable and copyable from the CLI and MCP.
- **Saved workflows** can be run from the CLI, MCP and socket API (no window screen yet).
- **Bring your keys:** read a tmux or TOML file of keys in Settings > Shortcuts, see what each key does, take only what you choose, and undo it with one Cmd+Z. The prefix waits for your next key, lists what can follow and never types an unbound key into the shell; tmux in a pane keeps its prefix.
- **Keys:** one key table, new keys and menus that show your real shortcuts. Some defaults moved: see the upgrade notes.
- **First steps, while you were away, Try Again and Start Now:** a new profile gets four first-step cards; after a break a card shows what needs you, failed, finished and still runs; a failed task retries in one click.
- **Copy buttons and Give to Agent** on finished commands; **messages that wait for a busy agent** can be edited, sent now or removed.
- **Search that fits the place:** the command palette starts with what fits where you are. Cmd+K on a tab, pane or workspace in it lists the same items as right-click.
- **Many agents stay readable:** the lead plus one agent, "2 of 5" arrows, the rest keep working without a pane and come back after a restart.
- **Text:** never below 12 pt, zoom scales the whole window, small windows keep the terminal.

## Known limits
Never tried: VoiceOver on a real Mac, other input languages and dead keys, a Linux window on a real screen, real system notifications, real servers and clusters. With bash, a command's output can be copied but not the command itself.
- A second window ends a theme being tried in the first.
- A notification click brings Seyal forward; it does not open the agent.
- Folding long output and the daily tip are not built.
- About 15 rarely used forms still ask for ids as text.
- In the command palette, Cmd+K on a server, pod, run or agent does not yet list everything that right-click does.
- Messages waiting for an agent and Try Again do not survive a service restart.
- Workflows have no screen in the window yet (CLI, MCP and socket API only).
