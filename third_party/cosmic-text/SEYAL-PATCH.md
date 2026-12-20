# Local patch of cosmic-text 0.19.0

Upstream: https://github.com/pop-os/cosmic-text, dual licensed MIT OR Apache-2.0 (see
`LICENSE-MIT` and `LICENSE-APACHE`). Trimmed to the library sources.

One change, so a variable face can be shaped and rasterised at an axis other than its default
(the system interface face needs its optical-size axis matched to the point size):

- `FontSystem::set_face_variations(id, axes)` and `FontSystem::face_variations(id)`: axis values
  fixed per face id.
- `Font::new` applies them to the shaper's location; `swash.rs` applies them to the scaler. One
  source for both, so advances and outlines agree.

Drop this directory and the `[patch.crates-io]` entry when upstream supports per-face axes.
