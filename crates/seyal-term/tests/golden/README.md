# Golden scenes

Small captures of the window chrome (640×400 at 1×, plus compact, large and 400×260 at 2×; eleven scenes), compared by `tests/golden.rs` within a tolerance (0.5% of pixels, 24 levels per channel).

Generated on Apple M5 Pro (Metal, hardware adapter) with the fonts installed on that Mac. The adapter name is in `ADAPTER`; on any other adapter, or a software one, the scenes are skipped and counted as skipped, never compared. Fonts and the adapter change pixels, so these images are not a cross-machine reference.

Regenerate on that hardware, review every changed image, then commit:

```sh
SEYAL_UPDATE_GOLDEN=1 scripts/test.sh -p seyal-term --test golden
```

`SEYAL_GOLDEN_OUT=<dir>` keeps the capture of a failing scene. Never refresh a baseline to hide a defect. Not GPU qualification.
