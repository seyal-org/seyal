# Golden scenes

Small captures of the window chrome, compared by `tests/golden.rs` within a tolerance (0.5% of pixels, 24 levels per channel). There are seventeen scenes:

- at 1×, in a 640×400 window: dark and light, from empty to 40 panes
- at 1×: compact (420×280) and large (960×600)
- at 2×: dark and light empty; dark busy, 10 and 40 panes; compact; and large, capped at 800×500 points (1600×1000 pixels)

Most scenes were generated on Apple M5 Pro (Metal, hardware adapter) with the fonts installed on that Mac. The adapter name is in `ADAPTER`. The compact scenes were refreshed on Apple M1 after the rail stopped drawing a "+0" overflow tile (#530). Comparison runs on any hardware adapter, within the same tolerance. A software adapter or no GPU skips the scenes, never compares them. Each skip names the reason and the adapter and is counted in `SEYAL-TEST-SKIPPED-TOTAL`. Fonts can still move pixels; a mismatch fails rather than skipping. Run with `SEYAL_REQUIRE_GOLDEN=1` so that any skip fails:

```sh
SEYAL_REQUIRE_GOLDEN=1 scripts/test.sh -p seyal-term --test golden
```

The token and focus checks in the same file need no baseline and place their samples from the `{"layout": "<file>"}` script step. The greyscale focus check runs on any adapter; token values and ring contrast are checked on hardware adapters only.

Regenerate on a hardware adapter, review every changed image, then commit:

```sh
SEYAL_UPDATE_GOLDEN=1 scripts/test.sh -p seyal-term --test golden
```

`SEYAL_GOLDEN_OUT=<dir>` keeps the capture of a failing scene, and the focus captures. Never refresh a baseline to hide a defect. Not GPU qualification.
