---
title: "Search, copy and record terminal output"
description: "Find text, jump between commands, select with the keyboard, type into several panes, and save output to a file."
---

The keys on this page are the macOS defaults. Every command is also in the palette: press **Cmd+Shift+P** and type its name.

## Copy one command and its result

**Not in release 1.0.0.** When your shell is bash or zsh with Seyal's shell integration, Seyal knows where each command started and ended. Point at a finished command, or choose it with the previous and next prompt keys, and a small strip shows how long it took (with "failed" after a non-zero exit), **Copy Output**, an arrow and **Run Again**.

- **Copy Output** copies the output. The arrow also offers **Command** (exactly as you typed it, as the shell reported it, several lines, quotes and tabs included) and **Command and Output**, each with its number of lines.
- What you copy has no prompt, right prompt, colours or line breaks made by the window width, and it holds every line, also those scrolled away. If the start of a very long output is no longer kept (see `term.scrollback_bytes`), the notice says how many lines were copied and that the beginning is gone.

**Not in release 1.0.0.** **Edit > Give to Agent...** gives the selected text (or, with nothing selected, the chosen or last command's output) to an agent with a sentence. The card shows exactly the lines that are sent. Lines that do not fit are cut and not sent, control and hidden characters are removed. A working agent gets it when it is done (as one line, breaks shown as a return mark), a free agent or one whose state Seyal cannot tell gets it now, an agent that is waiting on a question only gets it when done, and **New agent** starts in its own copy of the project. From a pane with an environment label the card names the server the lines come from.

**Not in release 1.0.0.** Messages that wait for an agent show at the bottom of its pane, up to two of them and "and N more", each with **Edit**, **Send Now** and **Remove**. The strip sits only on rows that hold no text and never on the line you type in, so it never covers anything. Where there is no such room (a small pane of about 50 by 10, a full-screen agent, text at the bottom) a count in the pane header opens the same list as a popover; **Waiting Messages...** in the command palette opens it with the keys (arrows move, Return presses, Backspace removes, Esc closes). **Edit** opens the message in a text field: Return saves and Esc leaves it as it was. The message keeps waiting while you edit, so if the agent takes it first it is sent as it was and the change is refused with a note. **Remove** shows a notice with **Undo**. If the agent failed, asks a question, waits for an approval or has ended, the messages stay and the strip says why; **Send Now** is dimmed, and pressing it shows Core's refusal. Nothing is typed into a question, a shell or an ended agent. A restarted window shows waiting messages again. After a restart of the Seyal service they come back as **Not sent** and nothing is sent by itself: see [messages that wait](/agents/coordination/). **Give to Agent...** is also in the terminal's right-click menu beside **Copy**; its list shows working agents first and starts on the agent the lines come from, else on a free one.
- **Not in release 1.0.0.** **Open Output** opens the whole output of that one command in a read-only **Output tab** of the window, beside Connections and Review. The tab is not part of your layout, is not saved and is not seen by agents: after a restart it is gone, and opening the same command's output again goes to the same tab. It counts for **Cmd+1** to **9**, can be moved, and **Cmd+W** or the tab's close button closes it. Its header shows the command, how it ended, how long it took and how many lines it printed. You can scroll (wheel, arrow keys, Page Up and Down, Home and End, or the scroll bar), select text with the pointer, find with **Cmd+F** (**Ctrl+F** on Linux; Return and **Cmd+G** go to the next match, with Shift the previous one), and copy with **Cmd+C** or **Copy All**. **Esc** closes find and nothing else; the tab has no Done or Close button. The view holds a snapshot read when you open it, with the same rules as **Copy Output**: no prompts, no colours, no breaks added by the window width, and a note when the beginning is no longer kept. Long lines wrap, and every character is shown as text; control and hidden characters are removed and nothing in the output is run. Your terminal does not change, and no key you press reaches the shell while the tab is in front. Open Output also shows for short output. There are five ways in: the **Open Output** button of the strip (where it fits), the last row of the **Copy Output** arrow's menu (always there), **Edit > Open Command Output** (disabled, and named so, when no finished command is kept), the command palette (type "output"), and the terminal's right-click menu, which opens the command you clicked on. From the menu bar and the palette it is the chosen or last finished command of the focused pane. If that command is no longer kept, Seyal says so. Copying from the view (**Copy All**, **Copy Selection**, **Cmd+C**, **Edit > Copy**) keeps everything Core read, hidden characters included, exactly as **Copy Output** does; only what is shown leaves them out. On a line with little free room the strip keeps its older buttons and leaves Open Output to the menu.
- **Run Again** types the command into the prompt line of the same pane. It never presses Return. It passes the same check as a paste, so a protected or remote pane asks first.
- **Cmd+Shift+C** copies the output of the chosen or last command when no text is selected; with text selected it copies the selection as before. **Cmd+Option+Shift+C** copies the command and its output. On Linux these are **Ctrl+Shift+C** and **Ctrl+Alt+Shift+C**. The **Edit** menu has the same items.

The strip never covers text. If the right side of the command's line is taken, for example by a right prompt, it moves to a free line of that command or above it. If no line has room, nothing is drawn, and the keys and the menu still work. No buttons appear where the shell does not report its commands (an ssh session to a server without integration), in a full-screen program, or on an agent's own screen. Agents and the CLI use the same actions, `session.command_results` and `session.copy_command`, within the access they already have.

## Find text in a pane

Press **Cmd+F** and type. The view jumps to the first match, and the bar shows your position, such as `3/12`.

| Key | What it does |
| --- | --- |
| **Enter** / **Shift+Enter** | Go to the next or previous match |
| **Option+C** | Match upper and lower case exactly, or stop doing so |
| **Esc** | Close the search |

To find a pane instead, press **Cmd+/** or choose **Search All Panes** in the palette. It searches pane, tab, workspace, session and agent names.

## Jump between commands

Press **Cmd+Shift+Up** or **Cmd+Shift+Down** (**Ctrl+Alt+Shift+Page Up** or **Page Down** on Linux) to scroll to the previous or next prompt. **Not in release 1.0.0**, which used **Cmd+Option+Up/Down** (**Ctrl+Alt+Shift+Up/Down** on Linux); those keys now move focus between panes. Past the last prompt, the view returns to the live screen. Nothing is sent to your shell.

This works in zsh, bash and fish while `terminal.shell_integration` is on, which is the default. The setting affects shells you start after changing it.

## Read a finished command from the CLI

**Not in release 1.0.0.** With shell integration enabled, start a new supported login shell. List its finished commands and read the latest retained output or use a result ID to pick a specific command.

```sh
seyal --ctl session.command_results '{"session":"SESSION_ID"}' # Not in release 1.0.0
seyal --ctl session.copy_command '{"session":"SESSION_ID"}' # Not in release 1.0.0
```

The list reports elapsed time, exit status and retained line counts. Output copy joins lines wrapped by pane width and omits colors and prompt text. Resize keeps results where their output survives. If scrollback dropped the beginning, `beginning_gone` is true and `lines` gives the retained count. A command with no output has zero lines. A command that prints one empty line has one line.

For a large copy, pass the returned `next_offset` as `offset` with the result `id`, `revision`, and the same `part`. The pane keeps one paged copy. If a later paged copy replaces it, configured redactions change, or the service restarts, start the copy again.

Use `part: "command"` or `part: "both"` when zsh, fish or Bash 4.4 and later supplied the original command. Bash 4.4 and later can report output and status through its pre-execution prompt, `PS0`. Bash supplies the command text as its history recorded it after history expansion, so a command continued over several lines appears joined the way Bash stores it. A command that Bash did not record (for example one that starts with a space under `HISTCONTROL=ignorespace`, a repeat under `ignoredups`, one that matches `HISTIGNORE`, or one that runs with history switched off) or that edited the history has no command text, and neither does a shell whose `PROMPT_COMMAND` runs another hook before Seyal's (a shared history could have changed), and while `set -x` or function tracing is on Bash reports none. Bash 3.2, including the Bash shipped with macOS, keeps prompt navigation and the exit marker. Finished command copies require the `PS0` feature introduced in Bash 4.4.

In Bash, command copies require a `PS0` that still begins with Seyal's own mark (text your startup files add after it is fine), prompt expansion and an untraced shell. In zsh, copies require a reported prompt end and a recognizable partial-line marker with `PROMPT_SP` and `PROMPT_CR` enabled. Seyal leaves existing `zle-line-init` widgets in place. If the prompt end is missing or a named `precmd` hook is present when the command starts or when Seyal checks the output boundary, Seyal withholds the result. When only command text is unavailable, the result gives a `command_unavailable` reason and the output can still be copied. Each command can retain up to 16 KiB of text. A pane keeps up to 64 KiB of command text in its result history, dropping the oldest command text first.

Copies are marked `untrusted_transcript`. The output can include background writes or the transcript of an outer command that ran a remote shell, nested shell or full-screen program. The actions follow your session read grants and mask configured secrets. Agents can call the same actions through MCP.

## Select text with the keyboard

Press **Cmd+Y** to start. The keys below move through the output and do not reach the program.

| Key | What it does |
| --- | --- |
| Arrow keys, or **H** **J** **K** **L** | Move the cursor |
| **Home** / **End**, **Page Up** / **Page Down** | Move to the start or end of the line, or by a page |
| **V** | Select characters |
| **Shift+V** | Select whole lines |
| **Ctrl+V** | Select a rectangle |
| **Y** | Copy the selection and finish |
| **Esc** | Finish without copying |

With the mouse, double-click selects a word and triple-click selects a line. See [navigate and copy](/start/keyboard/#navigate-and-copy).

## Pick a link, path or hash

Press **Cmd+Shift+H** to list the web addresses, file paths and commit hashes visible in your panes. A path is listed only when it starts with `/`, `./`, `../` or `~/`. Choose one with the arrow keys and press **Enter** to copy it, or press **1** to **9**. Press **O** to open a selected web address. **Esc** closes the list.

You can also [click links in the output](/terminal/workflows/#follow-links-in-terminal-output).

## Type into several panes at once

Press **Cmd+Option+I**, or choose **Type in All Panes**, to send your typing to every pane in the tab. Each pane shows a **BROADCAST** badge while this is on. Run the command again to stop. **Not in release 1.0.0**. Linux also has **Ctrl+Alt+Shift+I**.

**Not in release 1.0.0**. The first time you turn on **Type in All Panes**, Seyal asks you to confirm. If you cancel, it asks next time. Once you accept, Seyal remembers your choice. It asks each time you enable typing into protected panes.

The CLI uses the same rule. Run `seyal --ctl tab.broadcast '{"on":true}'`. If the response has `needs_confirm: true`, check its target tab and any protected panes before repeating the returned parameters with `"confirm":true`. Agents cannot answer this question.

A paste still goes only to the focused pane. To paste the same text into the panes you are broadcasting to, choose **Send Text to All Panes**. To choose the panes yourself, use **Select Several Panes**. Seyal asks first when your typing would reach a [protected pane](/terminal/connecting-machines/#environment-labels-and-protected-targets).

## Add a file path or an image

- Drop a file on a pane, or choose **Insert File Path…**, to type its quoted path. Nothing runs until you press **Return**.
- Copy an image and press **Cmd+V**. By default, Seyal saves the image to a file and types its path when the clipboard has no text to paste. Change this with `terminal.image_paste` in the [settings reference](/configure/config-reference/).

## Clear or repair a terminal

- **Clear Terminal** clears the screen. The running program is not touched.
- **Reset Terminal** repairs a terminal that shows garbled output. It resets the terminal's modes, colors, screen and scrollback after you confirm. The program keeps running.

## Save output to a file

Recording is off until you start it. It writes what the pane prints from then on, not what is already there.

First allow the folder. This command replaces the whole list of allowed folders, so run `seyal --ctl files.roots` first and include any you want to keep.

```sh
seyal --ctl files.roots '{"set":["/absolute/path/to/logs"]}'
```

Then start recording. Get the session ID from `seyal --ctl session.list`.

```sh
seyal --ctl capture.start '{"session":"SESSION_ID","path":"/absolute/path/to/logs/dev.log","redact":true}'
seyal --ctl capture.list
seyal --ctl capture.stop '{"session":"SESSION_ID"}'
```

Only your account can read the file. It holds the raw output, including color and cursor codes. Recording to a file that already exists is refused unless you add `"overwrite":true`. `redact` masks likely secrets line by line, but it can miss some, so read the file before you share it. A recording stops growing at 8 MiB unless you set `max_bytes`. If the folder is not allowed, the command answers `path is outside the authorized roots`.

To copy only what is on screen now, use `pane.capture`. It returns plain text, ANSI, HTML, SVG or PNG.

```sh
seyal --ctl pane.capture '{"session":"SESSION_ID","format":"plain"}'
```

To keep scrollback across restarts, see [saved terminal history](/help/support/#local-data-and-privacy).

## Keep text you paste often

Keep a snippet under a name and paste it into any session. Snippets last until the background service stops. Seyal asks for `"confirm":true` before it pastes several lines into a program that would run them one by one.

```sh
seyal --ctl buffer.set '{"name":"deploy","text":"make deploy ENV=staging"}'
seyal --ctl buffer.list
seyal --ctl buffer.paste '{"name":"deploy","session":"SESSION_ID"}'
```

**Not in release 1.0.0.** **Paste Saved Text…** lists your named snippets and rolling buffers such as `_1`.

## Record and replay input

A tape is a short text file of input to send to a session. `tape.record_start` records input that arrives through Seyal's actions, and `tape.record_stop` returns the tape. Seyal leaves out input typed at password prompts. Review a tape before you run it.

```sh
seyal --ctl tape.record_start '{"session":"SESSION_ID"}'
seyal --ctl session.send_text '{"session":"SESSION_ID","text":"echo hello\n"}'
seyal --ctl tape.record_stop '{"session":"SESSION_ID"}'
```

The returned tape looks like this:

```text
tape 1
# recorded; review before running. Secrets were omitted.
send "echo hello\n"
```

Pass the tape as `text` to `tape.run`. Use `"dry_run":true` to list the steps, then `"confirm":true` to send them.
