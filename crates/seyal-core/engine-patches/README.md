# Engine patches

The terminal engine is ghostty at the commit that `libghostty-vt-sys` pins, plus the fixes in this
directory. `../scripts/engine-source.sh` fetches that commit, applies the patches in name order and
refuses the result unless its git tree hash is the one recorded in `TREE`.

| File | Upstream commit | What it fixes |
|---|---|---|
| `0001-*` | `33d34cf5c` | cursor underflow on a text-presentation selector (VS15) under the cursor |
| `0002-*` | `33cda4dc5` | stale cell pointers when printing grows a page |
| `0003-*` | `e5840bb9b` | integer overflow in image placement geometry |

Not included: `9313d580c` (the OSC 8 scroll-clear crash). On the pinned commit it made
`fuzz_terminal` abort on an input the unpatched engine handles, with or without the upstream
follow-ups `65ff54c67` and `e257bb45e`.

Each patch changes the same lines as its upstream commit. The patched code is under the upstream MIT
license (`LICENSE` here).

To change the set: edit the patches, run the script, read the tree hash it reports and put it in
`TREE`. When the pinned commit moves, drop the patches the new commit already contains.
