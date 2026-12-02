# Porting prism-ui from GPUI to Rune — agent guide

This branch (`rune-rewrite`) rewrites the `prism-ui` crate from GPUI/gpui-kit to
[Rune](https://github.com/anomalyco/rune) (rev `fde24b22430e2e895693c9f23e1095456ded2468`).
The original GPUI implementation is preserved in `crates/prism-ui/legacy/` — **read it
first**; your job is to port its behavior, not reinvent it. `prism-core` is unchanged.

## Architecture (fixed — do not redesign)

- **Shared state**: `state::Shared` lives in a single `SharedHandle = Arc<Mutex<Shared>>`
  (`crates/prism-ui/src/state.rs`). Lock it with `state::lock(&handle)` (never hold the
  lock across `.await`, thread spawns, or view construction longer than needed — clone
  out what you need, drop the guard). Background writes go into `Arc<Mutex<..>>` slots,
  then `state::wake(&handle)` or `shared.wake_all()` wakes windows. Bump `shared.touch()`
  (revision counter) when you mutate shared data windows render.
- **Windows**: each window is a state struct + free functions:
  `fn view(s: &S, cx: &mut Cx<S>) -> El`, `fn setup(s: &mut S, waker: Waker)` (register
  the waker into shared!), `fn poll(s: &mut S, clock: f64, tx: &mut Tx) -> bool`
  (re-arm `tx.wake_after(250ms)` while live progress is showing). Windows open
  dynamically: build `rune::App::new(app_spec).init(move || MyWin::new(clone_args))`
  then `rune::open_window(rune::WindowSpec::from_app(key, app))` — `key` must be unique
  per window (`instance-<id>`, `settings`, `accounts`). See `instance_window.rs`.
  `AppSpec::init` takes a `fn` pointer (no captures) so we always pass
  `|| unreachable!()` and override with `.init(closure)`.
- **Async**: use `shared.runtime.spawn(async move { ... })` (tokio). Inside, mutate
  shared state/slots, then wake. There is no GPUI `cx` — anything GPUI did with
  `cx.spawn`/`cx.notify` maps to "write shared state + wake".
- **Theming**: `ui::palette(dark, &paths)` → `Palette` (bridge over `rune::tok`).
  Build it at the top of every view with `ui::system_dark(&paths, cx.system_dark())`.
  `ui::button`, `ui::sidebar_button`, `ui::modal_backdrop`, `ui::h_separator` are the
  shared widgets — use them so the app looks consistent. rune-kit components (Dialog,
  Select, TextInput, Checkbox, ...) are available; build a `rune_kit::Kit` with
  `Kit::neutral(dark)` when you need them. Root layout pattern:
  `rune_kit::root(body, overlay_layer_vec)`; dialogs/menus push into the layer vec.
- **Text fields**: `TextEdit::new("")` stored in your window/dialog state;
  `text_input(&edit, type_::BODY).on_edit(|s: &mut S| &mut s.field)`. The text is the
  public field `edit.text`.
- **i18n**: `shared.locale.text("English")` / `locale.format("{0} x", &[&v])` — keep
  using the exact same source strings as legacy so translations keep working.
- **Headless CLI**: `main.rs`'s `launch/import/instances/prepare/copy/export` commands
  are UI-independent and already work; don't touch them unless fixing a break.

## Rune API references (read these, they are exact)

- `/home/servitrum/Projects/rune-ref/crates/rune/README.md` — every feature, exhaustively.
- `/home/servitrum/Projects/rune-ref/examples/hello/src/main.rs` — minimal app.
- `/home/servitrum/Projects/rune-ref/examples/todo/src/main.rs` — keyed lists, scroll.
- `/home/servitrum/Projects/rune-ref/crates/rune-kit/README.md` — kit components.
- `/home/servitrum/Projects/rune-ref/crates/rune-kit/src/overlays/dialog.rs` — Dialog usage.
- Colors: `rune::color::hex("a1b2c3") -> Option<Color>` (NOT `rune::hex`); `color.alpha(f)`
  for opacity. `Color::WHITE/BLACK/TRANSPARENT` constants exist.
- `text_input(...).placeholder("hint", color)` takes TWO arguments (text + color).
- Element builders: `col()/row()/el()/text()`; `.key() .w() .h() .size() .w_full() .h_full()
  .grow() .shrink() .min_w() .min_h() .max_w() .max_h() .padding() .px() .py() .pt() .pb()
  .pl() .pr() .mx() .my() .mt() .mb() .ml() .mr() .gap() .fill() .radius() .border(w, color)
  .border_sides(t, r, b, l, color) .center() .center_y() .items_center() .items_start()
  .justify_end() .justify_between() .flex_wrap() .scroll(ScrollSpec::default())
  .hover_fill() .press_fill() .on_press(|s: &mut S| ..) .on_press_tx(|s, tx| ..)
  .on_double_press() .text() .font() .color() .truncate() .wrap() .single_line()
  .placeholder() .absolute() .pin() .opacity() .clip_soft()`.
  Scroll gotcha: a `.grow()` scroll viewport inside an auto-height column collapses to 0 —
  bound an ancestor height and put `.min_h(0.0)` on columns in between. `scroll` forces
  children `.shrink()` behavior — long text in scroll lists may need explicit widths.
- Images: window state holds `cache: Option<ImageCache>` created in `setup` with the
  waker. `cache.load_scaled(bytes, 64.0, scale)` → `image.pixels()` → `el().pixels(pixels)`.
- IMPORTANT: layout size units are points; `border_sides` order is (top, right, bottom, left).

## Build & verify (always from the crate workspace root)

```sh
cd /home/servitrum/Projects/prism-rs
CARGO_TARGET_DIR=/home/servitrum/Projects/rune-target cargo check -p prism-ui 2>&1 | tail -30
```

`CARGO_TARGET_DIR` is mandatory — it shares the 10+ minute dependency build with the
other agents. `.cargo/config.toml` already supplies `-L /tmp/xkbdev` rustflags; do not
override RUSTFLAGS. Never run plain `cargo build` in your worktree root without that env
var or you will rebuild the world and blow the disk.

Headless verification (debug builds include Rune tooling). This machine has no GPU —
software Vulkan (lavapipe) is installed user-space; BOTH env vars are required for any
`--snap`/`--tree` run:

```sh
export LD_LIBRARY_PATH=/home/servitrum/Projects/vulkan-local/usr/lib/x86_64-linux-gnu
export VK_ICD_FILENAMES=/home/servitrum/Projects/vulkan-local/lvp_icd_abs.json
CARGO_TARGET_DIR=/home/servitrum/Projects/rune-target cargo run -p prism-ui --bin prism-rs -- \
  --snap /tmp/snap-main.png
# then view the png; dump the element tree with --tree /tmp/tree.json;
# multi-window: --window <key>; scripted input: --script script.json --frames N
# GPU init takes ~8s under lavapipe — don't panic, do use generous timeouts.
```

The GUI must not be launched without `--snap`/`--tree` on this machine — there may be no
display. Instance-window scenes: `prism-rs --window instance-<id> --snap out.png`.

## Rules

- Port the legacy behavior faithfully, including error strings, confirmation flows and
  file formats. When the GPUI original does something Rune can't (rare), approximate and
  note it in a `// RUNE-PORT:` comment.
- Don't modify `prism-core` unless a genuine bug; don't touch `state.rs`, `ui.rs`,
  `main.rs`, or another module's files — the integration branch owns those. If you need
  a shared helper, define it in your own module.
- Text inputs, lists and dialogs must be keyboard accessible (`.role()`, `.label()`).
- Verify: `cargo check` clean (warnings in YOUR files fixed), plus a headless `--snap`
  render when your slice has a visible window/page. Iterate until it renders correctly.

## Instance-window page contract (pre-wired — signatures are fixed)

Every page module (`version_page.rs`, `mods_page.rs`, `resource_packs_page.rs`,
`shader_packs_page.rs`, `worlds_page.rs`, `screenshots_page.rs`, `notes_page.rs`,
`settings_page.rs`) is already registered in `main.rs` and wired into
`instance_window.rs`. Each exposes:

```rust
#[derive(Default)]
pub struct State { /* yours to fill: selections, TextEdits, TaskSlots, expanded rows */ }

pub fn poll(s: &mut InstanceWin) { /* drain task slots, cheap when idle */ }

pub fn view(s: &InstanceWin, p: &Palette) -> El { /* page content */ }
```

`InstanceWin` owns one field per page (`s.version`, `s.mods`, `s.worlds`, ...). Keep the
signatures exactly; everything else in the file is yours. Page-local modals: render them
inside your page tree as an absolutely-filled overlay (see `ui::modal_backdrop` usage in
`dialogs.rs`) or, for window-level overlays, store your dialog state in your `State` and
compose in `view`.

Background work pattern for pages:

```rust
// start: store slot in your State, spawn on the core runtime, wake when done
let slot = state::task_slot::<Result<Vec<Thing>, String>>();
s.worlds.load = Some(slot.clone());
let handle = s.shared.clone();
state::lock(&s.shared).runtime.spawn(async move {
    let result = do_io().await.map_err(|e| e.to_string());
    *state::slot_lock(&slot) = Some(result);
    state::wake(&handle);
});
// drain in poll(): take out of the slot, apply to State, request redraw via touch if shared
```

Helper: `state::lock(&handle)` gives `MutexGuard<Shared>` — all `Shared` fields are pub,
so you can implement page operations entirely in your own files. Use
`prism_core`'s APIs for real work (worlds, screenshots, mods, versions all live there —
read `crates/prism-core/src/` before writing any IO yourself).
