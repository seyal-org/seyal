# Rewind

A scrub bar for one pane, over what [the pane timeline](timeline.md) recorded. It is a view: the live terminal keeps running underneath and live output is never dropped or delayed.

## Open and leave

| | macOS | Linux / other |
|---|---|---|
| Rewind the focused pane | ⌘⇧R | Ctrl+Alt+R |

Ctrl+Shift+R stays the split rotation on Linux, and ⌥← stays the shell's word-left. The same command is the window action `ui.rewind {pane?, on?}` (command palette, `seyalctl`, MCP), so a script can open and close it. It needs the `control` scope: it changes what the person sees and holds their typing, but a caller with `control` can already type into or close the pane, and Esc always leaves. Esc or the same key leaves; the live view returns at once.

`keys.bind` cannot take `ui.rewind` yet: Core's key registry accepts only its own built-in actions, not window actions a client registers. Until it does, the default chord above is the only key.

## The bar

It sits under the pane header and covers the first rows of the pane body while open.

- **Segments** are the recorded states (working, needs you, failed, done, idle, background, no status), in the same status colours and marks as the header; the workspace colour is not used. The state name at the handle is written out, so colour is never the only signal. Small ticks above the track mark where a screen was kept.
- **Handle**: at the right end it is **Live**; elsewhere the label reads `Rewound -2m · 14:03:07 UTC` (relative time, then the clock in UTC; the window has no local-zone source that needs no unsafe code). Times are measured from when rewind opened; nothing is polled.
- **Keys**: ←/→ step to the previous or next recorded moment (a state change or a kept screen); Shift moves a tenth of the span; Home is the oldest, End is Live. A binding a person made for one of those keys wins.
- **Pointer**: click or drag on the track; the wheel over the pane header or bar steps.
- **Screen reader**: a slider named Rewind with the value text `2 minutes ago, Working`, increment/decrement, and a description of the keys or of why no screen is shown.

No easing is used, so reduced motion changes nothing; an idle rewound pane draws no frames, and live output does not redraw it.

## The past screen

When the handle sits at or after a kept screen, Term asks `pane.snapshot_at` for it and shows it instead of the live frame: read-only, slightly dimmed, no cursor, with a **Rewound - not live** badge in the header. One fetch is made per newly reached screen, and one at a time.

**Typing is held back** while rewind is open on a pane: text, keys, paste, mouse reports and the wheel over its body do not reach the program, and a toast says `Exit rewind to type` once. Window shortcuts still work. Selecting or copying text from the past screen is not implemented.

## Screen history is opt-in

States are recorded by default; screens are not (`timeline.snapshots`, off). With it off the bar still shows the states, the body is empty (no screen is made up) and the line under the bar reads `Screen history is off · turn on timeline.snapshots to see past screens`, with a **Turn on** button. The command palette has the same as `ui.rewind_history`.

Turning it on sets `timeline.snapshots` to true through the ordinary `settings.set`, from the person's own connection (see below for who may call the action). Term tells the person: screens are kept in memory only, secrets are masked (best effort), for `timeline.max_age_mins` (60 by default); turn it off with the same setting. Screens recorded before that do not exist, so the bar fills as time passes. The default is not changed.

The action `ui.rewind_history` needs the `approve` scope, which agent profiles (including `mcp`) do not hold, so an agent cannot call it; this matches the consent rule for every `timeline.*` setting. The button and the palette are the person's. `ui.rewind` carries no such switch: any parameter beyond `pane` and `on` is dropped before it reaches the window. If the service has no settings action, the control is greyed with a message; a refusal is shown as it was given.

## Other messages

- An older service without `pane.timeline`: `Rewind needs a newer service: it records no timeline`.
- Nothing recorded (pane out of `timeline.scope`, or `timeline.states` off, or no history yet): a message, and rewind does not open.
- A kept screen that has expired or been dropped for the byte caps: the bar stays and says `Screen no longer available`.
