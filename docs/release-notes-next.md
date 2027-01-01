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
- **Search** in its first stage; **command results** readable and copyable from the CLI and MCP.
- **Saved workflows** can be run from the CLI, MCP and socket API (no window screen yet).
- **Keys:** one key table, new keys and menus that show your real shortcuts. Some defaults moved: see the upgrade notes.

## Known limits
Never tried: VoiceOver on a real Mac, other input languages and dead keys, a Linux window, the fish shell, bash 4.4+ command results, real system notifications, real servers and clusters. Not in this release: agents without a pane, copy buttons and Give to Agent, search stage 2, first steps/retry/while you were away, readable text and zoom, workflows in the window.
