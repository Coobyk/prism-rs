# prism-rs agent notes

## Build & test (this machine)

- The Rune UI dependency build is huge (~20 min cold). ALWAYS use the shared
  target dir: `CARGO_TARGET_DIR=/home/servitrum/Projects/rune-target cargo check|build|test`.
- `.cargo/config.toml` adds `-L /tmp/xkbdev` for the `libxkbcommon.so`/
  `libdbus-1.so` linker shims (system has runtime libs but no -dev packages).
  If `/tmp/xkbdev` is gone (tmpfs), recreate: `mkdir -p /tmp/xkbdev &&
  ln -s /usr/lib/x86_64-linux-gnu/libxkbcommon.so.0 /tmp/xkbdev/libxkbcommon.so &&
  ln -s /usr/lib/x86_64-linux-gnu/libdbus-1.so.3 /tmp/xkbdev/libdbus-1.so`.
- Tests: `cargo test -p prism-core` (239 tests), `cargo test -p prism-ui` (31 tests).

## Headless GUI verification

No GPU on this box; software Vulkan lives in `~/Projects/vulkan-local`
(user-space lavapipe, extracted debs — no sudo). Required env:

```sh
export LD_LIBRARY_PATH=/home/servitrum/Projects/vulkan-local/usr/lib/x86_64-linux-gnu
export VK_ICD_FILENAMES=/home/servitrum/Projects/vulkan-local/lvp_icd_abs.json
prism-rs --snap out.png                      # render main window
prism-rs --window instance-<id> --snap o.png # a secondary window
prism-rs --script script.json --snap o.png   # scripted input, see rune README
```

GPU init is ~8s under lavapipe; use timeouts of 90-150s. Script format:
`{"events": [{"t": 0.3, "type": "tap", "key": "tile-testpack"}]}` — keys come
from element `.key(...)` in the view code. `--tree` dumps the element tree.

## Layout

- `crates/prism-core`: UI-independent launcher logic (never needed GPUI changes).
- `crates/prism-ui/src`: Rune port. `state.rs` = shared `Arc<Mutex<Shared>>`
  across windows; `ui.rs` = palette/widgets. Windows are dynamic
  (`rune::open_window` with per-window key). Instance pages are pre-wired in
  `instance_window.rs` with `State`/`poll`/`view` contract per page module.
- `crates/prism-ui/legacy/`: original GPUI implementation, reference only.
- `PORTING.md`: the GPUI→Rune porting guide used for the rewrite.
