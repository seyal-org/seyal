# Typed `ssh` to a protected host: before and after

`ssh mac-mini` typed into a local pane, with `mac-mini` saved as "build box" and labelled `prod`.
"Before" is commit `8e2a7754` (ahead of #660); "after" adds #660 and the pane protection.

| | Before | After |
|---|---|---|
| While `ssh` runs | ![before](before-typed.png) | ![after](after-typed.png) |
| Pasting two lines | ![before](before-paste.png) | ![after](after-paste.png) |

Captured on Linux with the `--snapshot` scene runner on a software adapter (llvmpipe), 1280×720 at
scale 2 and downsized. `ssh` reached a local listener that accepts and says nothing, so no host was
contacted. This is not GPU, macOS or accessibility qualification.
