# Use the terminal

A **workspace** groups related tabs, such as one project or repository. A **tab** contains a layout of panes. A **pane** displays one terminal session. A **named service session** is a separate background runtime with its own layout and socket.

## Arrange your work

Keep an editor or coding agent in one pane and tests or logs in another. Click a pane to focus it, drag a divider to resize it, or double-click a pane header to zoom and restore it. Drag a pane by its header to move it.

| Task | macOS default |
| --- | --- |
| New workspace | Cmd+N |
| New tab | Cmd+T |
| Split right / down | Cmd+D / Cmd+Shift+D |
| Search terminal scrollback | Cmd+F |
| Open the action palette | Cmd+Shift+P |
| Toggle the pane sidebar | Cmd+Backslash |
| Show changes / files | Cmd+Shift+G / Cmd+Shift+O |
| Jump to a blocked agent | Cmd+J |
| Inspect effective shortcuts | Cmd+? |

Use the palette for actions such as resizing, moving panes, or choosing a layout. See the [complete keyboard reference](https://github.com/seyal-org/seyal/blob/main/docs/term-keys.md).

## See what needs attention

Start an installed coding agent as you normally would from a pane. When Seyal recognizes it, the pane header and sidebar show its state. **Observed** is inferred from terminal output. **Claimed** is reported by the agent. Check the pane for the actual prompt or result before responding. The bell lists agents that need input or have finished. **Cmd+J** cycles through agents that are blocked.

The Changes panel shows a diff for the selected file. The Files panel browses allowed directories and can type a quoted path into the focused terminal. Pressing Enter in the file list inserts the path for you to review before submitting a shell command.

## Leave work running or end it

| Action | Result |
| --- | --- |
| Close the window | The background service keeps shells running. Reopen Seyal to return to them. |
| Close a pane and confirm | The pane's shell ends. Reopening that pane starts a fresh shell in its directory. |
| Choose **Quit Seyal and end all shells** in the palette | The service ends its shells and keeps the saved layout. |
| Restart the service or Mac | Seyal can restore the layout and working directories with fresh shells. Restart any programs you still need. |

[Configure the terminal](configuration.md) or [manage named runtimes from the CLI](cli.md#named-service-sessions).
