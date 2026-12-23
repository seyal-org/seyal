# Golden scenes

Small captures of the window chrome, compared by `tests/golden.rs` within a tolerance (0.5% of pixels, 24 levels per channel). There are seventeen scenes:

- at 1×, in a 640×400 window: dark and light, from empty to 40 panes
- at 1×: compact (420×280) and large (960×600); the compact scenes show a "+0" rail tile (#530)
- at 2×: dark and light empty; dark busy, 10 and 40 panes; compact; and large, capped at 800×500 points (1600×1000 pixels)

Generated on Apple M5 Pro (Metal, hardware adapter) with the fonts installed on that Mac. The adapter name is in `ADAPTER`. Fonts and the adapter change pixels, so these images are not a cross-machine reference. On any other adapter, a software adapter or with no GPU, the scenes are skipped, never compared. Each skip names the reason and the adapter and is counted in `SEYAL-TEST-SKIPPED-TOTAL`. On the reference Mac, run with `SEYAL_REQUIRE_GOLDEN=1` so that any skip fails:

```sh
SEYAL_REQUIRE_GOLDEN=1 scripts/test.sh -p seyal-term --test golden
```

The token and focus checks in the same file need no baseline and place their samples from the `{"layout": "<file>"}` script step. The greyscale focus check runs on any adapter; token values and ring contrast are checked on hardware adapters only.

Regenerate on that hardware, review every changed image, then commit:

```sh
SEYAL_UPDATE_GOLDEN=1 scripts/test.sh -p seyal-term --test golden
```

`SEYAL_GOLDEN_OUT=<dir>` keeps the capture of a failing scene, and the focus captures. Never refresh a baseline to hide a defect. Not GPU qualification.
