# Floating pane: layout compatibility and recovery

Status: built on branch `ds-f-float`. Owner request: bring back a pop-out pane (floating panes were
removed earlier, see `docs/tasks/no-float.md`; this is a deliberate, smaller return).

## Model

`Tab.floating: Option<{pane, rect:[x,y,w,h]}>` (fractions of the tab area). The floating pane
**stays a leaf of the split tree** (`Tab.root`); the tiles are laid out from the tree without it
(`tab_rects`, `balance`, resize). One floating pane per tab. `rects` from `layout.get` lists the
tiles first and the card last (draw order).

Actions: `pane.float`, `pane.dock`, `pane.float_rect`, `pane.float_toggle` (control scope, targeted
except the toggle). Policy revision 8 -> 9 (four actions added).

## Compatibility and recovery

- Additive, optional field, omitted when unset: **no schema bump**. A snapshot written before this
  loads unchanged; `LAYOUT_SCHEMA` stays 3.
- Downgrade: an older build ignores the field and tiles the pane at its tree position, so a running
  shell is never lost or hidden (a stored card rectangle is simply dropped).
- Anything that removes a pane or leaves fewer than two (close, move, break out, load of a stale
  file) docks the card: `heal_floats` runs after every layout action and on load; a rectangle is
  clamped into the tab with a 20% minimum.
- The card is also clamped in Term to 280 x 170 pt so a small window never makes it unusable; the
  stored fractions are not rewritten by that.
