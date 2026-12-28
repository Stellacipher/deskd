# deskd trial (phase 1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rust daemon with one working menu, Mouse & trackpad, that can be measured against the Python version so Jake can decide whether to go on.

**Architecture:** Four crates: `deskd-core` (no GTK), `deskd-ui` (window, rows, keys, styles, host), `deskd-pointer` (settings without GTK, plus the menu) and `deskd` (commands, registry, daemon). The daemon is a GTK application that keeps its menus built and hidden; `deskd toggle NAME` reaches it over D-Bus. TOML is the source of truth; deskd writes a tab-separated copy that `pointer.lua` reads.

**Tech Stack:** Rust 2024, gtk4 0.11, gtk4-layer-shell 0.9, serde, toml 1, toml_edit 0.25, clap 4, anyhow, tracing.

**Spec:** `docs/superpowers/specs/2026-12-28-deskd-design.md`

**The Python code being ported** (in `~/.config/waybar/scripts/hyprbar`): `barpopup.py`, `barpopup.css`, `menu_popup.py`, `pointer.py`, `pointer_popup.py`, `pointer_test.py`, `appearance.py`, `hypr_ipc.py`. Where this plan is silent, their behavior decides.

## Global Constraints

- No GTK in `deskd-core`, nor in `deskd-pointer/src/settings.rs`. No tokio.
- Every TOML key is optional; a missing file means defaults. Unknown keys are mistakes, so a typo is reported.
- Saving a file applies it at once. A mistake keeps the last good settings and shows a notification with file and line; with none yet, that file's defaults are used.
- Menus change only the key concerned, so comments and order survive.
- Only `edge = "top"` works. Other values give a clear message.
- Nothing outside `deskd-ui` knows where a menu sits.
- Text size 12-22 (default 18), row spacing 2-16 (7), corners 0-30 (12), opacity 50-100 (95), animation off/fast/normal/slow = 0/120/220/400 ms (normal). Stylesheets are written for 15px text.
- Pointer numbers go from 0.1 to 10.0. Defaults: 1.0, 1.0, 1.0, trackpad scroll 0.3, both switches off.
- `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` stay clean.
- Tests never touch the real `~/.config`, `~/.local/state` or the running Hyprland.

## Decisions that differ from or add to the spec

- **Weston tests cover contents, keys and colors only.** It has no layer-shell, so the position is checked in a real Hyprland session (Task 7).
- **`eval` goes through Hyprland's socket**, not `hyprctl`. The reply is exactly `ok` when accepted.
- **Trackpad names live in the state file, not in `pointer.toml`.** They are found, not chosen.
- **`deskd import`** converts `hypr/pointer.conf` once. It never overwrites an existing `pointer.toml`.
- **`look.toml` is read but not converted.** The Python Appearance menu still owns the look until phase 2, so changes made there don't reach deskd during the trial.

## Review Focus

- `pointer.toml` is a symlink (dotfiles): saving must write through it, not replace it. Task 1.
- The TOML has a mistake while the menu changes a value: the file must stay as it is and the menu says why. Task 2.
- An editor saves in several steps: no notification for a half-written file. Task 5.
- A key is held while values apply: every step counts, and the last one is what gets saved. Task 6.
- Hyprland isn't reachable: settings are kept and nothing crashes or hangs. Task 2.

---

### Task 1: Workspace and `deskd-core`

**Files:** Create `Cargo.toml`, `.gitignore` (`/target`), `crates/deskd-core/{Cargo.toml,src/lib.rs,src/config.rs,src/paths.rs,src/hypr.rs,src/text.rs}`. Tests sit in each module.

**Interfaces — produces:**

```rust
// paths.rs: explicit, so tests use a temporary folder
#[derive(Clone, Debug)] pub struct Paths { pub config: PathBuf, pub state: PathBuf, pub user_config: PathBuf }
impl Paths { pub fn from_env() -> anyhow::Result<Self>; }   // ~/.config/deskd, ~/.local/state/deskd, ~/.config; honors XDG_*

// config.rs
pub struct ConfigError { pub file: PathBuf, pub line: Option<usize>, pub message: String } // Display: "pointer.toml, line 3: ..."
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> Result<T, ConfigError>;
pub enum Change { Set(toml_edit::Value), Remove }
pub fn edit(path: &Path, changes: &[(&str, &str, Change)]) -> Result<(), ConfigError>; // (table, key, change)
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()>;

// hypr.rs
#[derive(Clone)] pub struct Hypr { /* socket folder */ }
impl Hypr {
    pub fn from_env() -> Option<Self>;
    pub fn at(dir: PathBuf) -> Self;
    pub fn request(&self, command: &str) -> std::io::Result<String>; // 2 s timeout
    pub fn eval(&self, lua: &str) -> Result<(), String>;             // Err holds Hyprland's reason
    pub fn mice(&self) -> std::io::Result<Vec<String>>;
    pub fn bar_height(&self) -> i32;                                 // 29 if unknown
}

// text.rs
pub fn clean(text: &str) -> String;                 // control characters become spaces, then trimmed
pub fn has_words(text: &str, search: &str) -> bool; // every word, ignoring case
```

- [ ] **Step 1: Write the failing tests**

```rust
// config.rs
fn missing_file_is_defaults();            // load::<Sample>(nonexistent) == Sample::default()
fn mistake_names_file_and_line();         // "a = 1\nb = \"x\"\n" with b: i64 -> line == Some(2), Display starts "sample.toml, line 2: "
fn unknown_key_is_a_mistake();            // line == Some(1)
fn edit_keeps_comments_and_order();       // "# top\n[t]\nb = 1 # why\na = 2\n", set t.b = 3 -> "# top\n[t]\nb = 3 # why\na = 2\n"
fn edit_creates_file_folder_and_table();
fn remove_leaves_other_keys();
fn edit_refuses_a_broken_file();          // Err, and the bytes are unchanged
fn write_goes_through_a_symlink();        // the link is still a link, its target has the new text
// hypr.rs, against a UnixListener in a temp folder
fn eval_accepts_only_ok();                // "ok" -> Ok(()), "error: x" -> Err("error: x")
fn bar_height_reads_waybar();             // {"M":{"levels":{"3":[{"y":2,"h":27,"namespace":"waybar"}]}}} -> 29
fn bar_height_without_hyprland_is_29();
// text.rs
fn cleans_control_characters();           // "a\nb\x1b" -> "a b"
fn finds_every_word();                    // has_words("Mouse & Trackpad", "PAD mouse"), !has_words("Mouse", "mouse x")
```

- [ ] **Step 2:** `cargo test -p deskd-core`. Expected: fails to compile, functions missing.
- [ ] **Step 3: Implement.** `edit` keeps a value's decor (its trailing comment). `write_atomic` resolves symlinks, then renames a temporary file from the same folder.
- [ ] **Step 4:** `cargo test -p deskd-core`. Expected: all pass.
- [ ] **Step 5:** Commit `feat: add deskd-core`.

### Task 2: Pointer settings

**Files:** Create `crates/deskd-pointer/{Cargo.toml,src/lib.rs,src/settings.rs}`.

**Interfaces — consumes:** `config`, `Paths`, `Hypr`. **Produces:**

```rust
#[derive(Clone, Copy, PartialEq, Debug)] pub struct Speed(f64);   // TryFrom<f64>, 0.1..=10.0
impl Speed { pub fn get(self) -> f64; pub fn step(self, by: i32) -> Self; pub fn parse(text: &str) -> Option<Self>; } // Display "1.0"
pub struct PointerConfig { pub mouse: Mouse, pub trackpad: Trackpad }
pub struct Mouse { pub sensitivity: Speed, pub scroll: Speed }
pub struct Trackpad { pub sensitivity: Speed, pub scroll: Speed, pub natural_scroll: bool, pub tap_to_click: bool }
pub fn render(config: &PointerConfig, trackpads: &[String]) -> String;   // what pointer.lua reads
pub fn parse_old(text: &str) -> (PointerConfig, Vec<String>);            // skips bad lines
pub struct Store { /* paths, hypr */ }
impl Store {
    pub fn new(paths: Paths, hypr: Option<Hypr>) -> Self;
    pub fn load(&self) -> Result<PointerConfig, ConfigError>;
    pub fn known_trackpads(&self) -> Vec<String>;
    pub fn apply(&self, config: &PointerConfig, trackpads: &[String]) -> Result<(), String>;
    pub fn save(&self, old: &PointerConfig, new: &PointerConfig, trackpads: &[String]) -> Result<(), String>;
    pub fn import(&self) -> anyhow::Result<bool>;                        // false: nothing to do
}
pub fn match_trackpads(kernel: &[String], mice: &[String]) -> Vec<String>;
pub fn connected_trackpads(hypr: &Hypr) -> Vec<String>;
```

`pointer.toml` has `[mouse]` (`sensitivity`, `scroll`) and `[trackpad]` (`sensitivity`, `scroll`, `natural_scroll`, `tap_to_click`). The state file is `<state>/hypr/pointer.conf`, in the format `pointer.lua` already reads. `apply` writes it and evals `package.loaded.pointer = nil; assert(require("pointer"), "settings rejected")`; if Hyprland refuses, it restores the old file and evals again. With `hypr: None`, or no answer, the file is kept and it returns `Ok`. `save` applies first and edits the TOML only once accepted; a value equal to its default is removed from the TOML.

- [ ] **Step 1: Write the failing tests.** Port every case of `pointer_test.py` with its exact values (`accepts_the_range`, `rejects_everything_else`, `round_trip`, `skips_bad_lines`, `matches_hyprland_names`, `matches_numbered_duplicates`, `no_trackpads`, `steps`), then add:

```rust
fn range_mistake_names_the_line();       // "[mouse]\nscroll = 50\n" -> line Some(2), message mentions "0.1 to 10"
fn whole_numbers_are_accepted();         // "scroll = 2" -> 2.0
fn save_changes_one_key();               // a comment and another key survive
fn rejected_change_is_undone();          // both files byte-identical to before; two evals sent
fn rejected_first_change_leaves_no_file();
fn broken_toml_is_not_overwritten();     // save -> Err naming the line; TOML and state file unchanged
fn saves_without_hyprland();             // hypr None -> Ok, both files written
fn import_converts_once();               // true, then false; an existing pointer.toml is never changed
fn defaults_match_pointer_lua();         // reads user_config/hypr/pointer.lua; skipped if absent
```

- [ ] **Step 2:** `cargo test -p deskd-pointer`. Expected: fails to compile.
- [ ] **Step 3: Implement.** Steps are 0.1 below 2 (and going down from 2), otherwise 0.5, rounded to 2 decimals. `save` checks that the TOML parses before applying anything.
- [ ] **Step 4:** `cargo test -p deskd-pointer`. Expected: all pass.
- [ ] **Step 5:** Commit `feat: add pointer settings`.

### Task 3: Look, edge and keys (`deskd-ui`, without a window)

**Files:** Create `crates/deskd-ui/{Cargo.toml,src/lib.rs,src/look.rs,src/edge.rs,src/keys.rs,src/style.css}`.

**Interfaces — produces:**

```rust
pub enum Edge { Top, Bottom, Left, Right, Center }     // look.toml: lowercase names
pub enum Along { Start, Center, End }
impl Edge { pub fn supported(self) -> bool; pub fn css_class(self) -> &'static str; /* "edge-top" */ }
pub struct Look { pub theme: Option<String>, pub text: Text, pub menus: Menus }   // Text { size }, Menus { edge, row_spacing, corners, opacity, animation }
impl Look { pub fn px(&self, size: f64) -> i32; pub fn scale(&self, css: &str) -> String; pub fn variables(&self) -> String; pub fn slide_ms(&self) -> u32; }
#[derive(Default)] pub struct Held { /* .. */ }
impl Held { pub fn press(&mut self, key: u32, now: Instant) -> bool; pub fn release(&mut self, key: u32); pub fn carry(&self, now: Instant) -> Held; pub fn clear(&mut self); }
```

- [ ] **Step 1: Write the failing tests**

```rust
fn defaults();                        // 18, 7, 12, 95, Normal (220), Top
fn out_of_range_names_the_line();     // "[text]\nsize = 40\n" -> line 2
fn other_edges_say_not_yet();         // edge = "bottom" -> Err, message contains "only \"top\" works for now", line set
fn scale_resizes_all_but_thin_lines();// size 18: "a{margin:10px 2px;font-size:15px}" -> "a{margin:12px 2px;font-size:18px}"
fn variables_match_python();          // "@define-color menuBg alpha(@base, 0.95);\nwindow { --corner: 12px; --row-pad: 8px; }\n"
fn repeat_is_noticed();               // press false, press true, release, press false
fn carried_key_expires_after_800ms(); // carried: at 700 ms press is true; on a fresh copy, at 900 ms false
```

- [ ] **Step 2:** `cargo test -p deskd-ui --lib`. Expected: fails to compile.
- [ ] **Step 3: Implement.** Port `appearance.py`'s `px`, `scale` and `variables`, and `_press` with `CARRY_S = 0.8`. `style.css` is `barpopup.css` plus `.pt-section` as `.mn-section`, with border sides and corner radii moved under `.card.edge-top`.
- [ ] **Step 4:** `cargo test -p deskd-ui --lib`. Expected: all pass.
- [ ] **Step 5:** Commit `feat: add look, edge and held keys`.

### Task 4: Rows, window and host (`deskd-ui`)

**Files:** Create `crates/deskd-ui/src/{menu.rs,rows.rs,window.rs,host.rs,style.rs}`, `crates/deskd-ui/tests/menus.rs`, `scripts/test-headless.sh`.

**Interfaces — produces:**

```rust
pub trait Menu: 'static {
    const NAME: &'static str;
    const ALONG: Along;
    const WIDTH: i32;                                   // for 15px text
    type Config: DeserializeOwned + Default + 'static;
    fn new(ctx: &Context, config: Self::Config) -> Rc<Self> where Self: Sized;
    fn build(self: &Rc<Self>, card: &Card);
    fn rows(&self) -> Vec<Row>;                         // selectable now, top to bottom
    fn opened(&self) {}
    fn closed(&self) {}
    fn config_changed(&self, _config: Self::Config) {}
}
#[derive(Clone)] pub struct Context { pub paths: Paths, pub hypr: Option<Hypr>, /* handle to the host */ }
impl Context { pub fn notify(&self, title: &str, text: &str); }
#[derive(Clone)] pub struct Card { /* .. */ }
impl Card { pub fn title(&self, text: &str); pub fn section(&self) -> Card; pub fn add(&self, row: &Row); pub fn status(&self) -> Status; pub fn set_visible(&self, on: bool); }
#[derive(Clone)] pub struct Row { /* .. */ }
impl Row {
    pub fn action(key: &str, text: &str, letter: Option<char>, confirm: Option<&str>, run: impl Fn() + 'static) -> Row;
    pub fn toggle(key: &str, text: &str, changed: impl Fn(bool) + 'static) -> Row;
    pub fn number(key: &str, text: &str, spec: NumberSpec, changed: impl Fn(f64) + 'static) -> Row;
    pub fn back() -> Row;
    pub fn set_on(&self, on: bool); pub fn set_number(&self, value: f64); pub fn set_enabled(&self, on: bool);
}
pub struct NumberSpec { pub lowest: f64, pub highest: f64, pub step: fn(f64, i32) -> f64, pub parse: fn(&str) -> Option<f64> }
pub struct Host { /* .. */ }                            // one open menu at a time
impl Host {
    pub fn new(app: &gtk4::Application, ctx: Context) -> Rc<Host>;
    pub fn add<M: Menu>(self: &Rc<Self>);
    pub fn toggle(&self, name: &str) -> bool; pub fn open(&self, name: &str) -> bool; pub fn close(&self); pub fn current(&self) -> Option<&'static str>;
    pub fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool; pub fn key_released(&self, key: gdk::Key);
}
```

`window.rs` is the only file that calls layer-shell. It ports `BarPopup._build`, `_reveal_soon` and `_on_press`: a full-screen overlay below the bar, exclusive keyboard while open, a slide after 3 frames, and closing on Esc or a click outside. If layer-shell isn't supported it is an ordinary window, which the tests rely on. Back opens the Python `settings` popup over D-Bus (`org.jakestarr.barpopups`, action `open`) when no deskd menu led here.

`test-headless.sh` starts `weston --backend=headless` on its own socket in a temporary `XDG_RUNTIME_DIR`, runs `cargo test --workspace -- --ignored` with `WAYLAND_DISPLAY` set, and stops Weston. GTK tests are `#[ignore]`d otherwise and share one thread, so each test binary has one `#[test]` that runs its cases in turn.

- [ ] **Step 1: Write the failing cases** in `tests/menus.rs`, using a small sample menu:

```rust
down_and_up_wrap_around();
enter_toggles_a_switch_once_while_held();        // press, press -> one change
left_and_right_step_a_number_while_held();       // 3 presses -> 3 changes
typing_a_number();                               // Enter, "2.5", Enter -> changed(2.5)
typing_nonsense_says_the_range();                // status "Enter a number from 0.1 to 10", nothing changed
escape_cancels_typing_then_closes();
confirmation_needs_y_or_a_second_enter();        // the letter alone never confirms; N and moving away disarm
opening_twice_keeps_one_window();
colors_come_from_the_palette();                  // rendered pixel of the selected row == @surface, in two palettes
card_fits_at_every_text_size();                  // 12..=22: card width == min(px(WIDTH), screen), no label wider than the card
```

- [ ] **Step 2:** `scripts/test-headless.sh`. Expected: fails to compile.
- [ ] **Step 3: Implement.** Rows hold their GTK widget and a kind enum; `Host::key` ports `MenuPopup._on_key` and `NumbersPopup._on_key`. The palette is `user_config/waybar/colors.css`, joined with the variables and `style.css` in one provider at `USER + 1`, and reloaded on opening if it changed. Set `gtk-font-rendering` to manual.
- [ ] **Step 4:** `scripts/test-headless.sh`. Expected: all pass.
- [ ] **Step 5:** Commit `feat: add menu window, rows and host`.

### Task 5: The program and live reload

**Files:** Create `crates/deskd/{Cargo.toml,src/main.rs,src/registry.rs,src/daemon.rs,src/client.rs}`, `crates/deskd-ui/src/reload.rs`, `systemd/deskd.service`. Test: `crates/deskd/tests/commands.rs`.

**Interfaces — produces:** `registry::register(host: &Rc<Host>)`, the one list of menus; `registry::check(paths: &Paths) -> Vec<ConfigError>`; `reload::watch(host: &Rc<Host>)`.

Commands: `daemon`, `toggle NAME`, `open NAME`, `config check`, `import`. The application id is `org.jakestarr.deskd`, with actions `toggle` and `open` taking a string. If the daemon isn't running, `toggle` and `open` start `deskd.service` and retry for 3 s. An unknown name exits with 1 and lists the known ones. The service has `Restart=on-failure`, `PartOf=` and `After=graphical-session.target`.

- [ ] **Step 1: Write the failing tests**

```rust
// commands.rs, running the built program with HOME and XDG_* in a temporary folder
fn config_check_is_quiet_when_fine();      // exit 0
fn config_check_names_every_mistake();     // mistakes in look.toml and pointer.toml: exit 1, both "FILE, line N: " shown
fn unknown_menu_lists_the_known_ones();    // `toggle nope`: exit 1, stderr contains "pointer"
// reload.rs, #[ignore]d GTK cases
saving_applies_at_once();                  // the sample menu gets config_changed within 1 s
a_mistake_keeps_the_last_good_settings();  // no config_changed; one notification naming the line
a_half_written_file_is_not_reported();     // broken, then valid 20 ms later -> no notification
replacing_the_file_is_noticed();           // rename over it, as editors do
```

- [ ] **Step 2:** `cargo test -p deskd` and `scripts/test-headless.sh`. Expected: new cases fail.
- [ ] **Step 3: Implement.** Watch the folder, not the files, with a 100 ms pause after the last event. Create the folder if missing. Skip a config equal to the last one, which also covers the menu's own saves.
- [ ] **Step 4:** Run both again. Expected: all pass.
- [ ] **Step 5:** Commit `feat: add the deskd program with live reload`.

### Task 6: Mouse & trackpad menu

**Files:** Create `crates/deskd-pointer/src/menu.rs`, `crates/deskd-pointer/tests/menu.rs`. Modify `crates/deskd/src/registry.rs`.

**Interfaces — consumes:** `Menu`, `Row`, `Card`, `Store`. **Produces:** `pub struct PointerMenu; impl Menu` with `NAME = "pointer"`, `ALONG = Along::Center`, `WIDTH = 460`.

Contents, as in `pointer_popup.py`: title "Mouse" with Sensitivity and Scroll speed; title "Trackpad" with Sensitivity, Scroll speed, Natural scroll and Tap to click; a status line; "Reset to defaults" (letter R, "Reset all of these?"); Back.

- [ ] **Step 1: Write the failing cases**, with a fake Hyprland socket:

```rust
trackpad_rows_hide_without_a_trackpad();
a_change_reaches_toml_and_state_file();
holding_a_key_saves_the_last_value();       // 10 quick steps from 1.0 -> 2.0 in the TOML, fewer than 10 evals
closing_right_after_a_change_still_saves();
a_rejected_change_shows_the_old_value();    // status "Hyprland rejected that setting"
a_broken_toml_is_explained_in_the_menu();   // status names the line
reset_clears_the_toml_and_disables_itself();
editing_the_toml_updates_the_open_menu();
unplugged_trackpads_keep_their_speed();     // a known name stays in the state file
```

- [ ] **Step 2:** `scripts/test-headless.sh`. Expected: new cases fail.
- [ ] **Step 3: Implement.** Changes apply 120 ms after the first one; `closed` applies at once if one is waiting. A TOML edited by hand goes through `Store::apply`, and a refusal is a notification.
- [ ] **Step 4:** Run again. Expected: all pass.
- [ ] **Step 5:** Commit `feat: add the mouse and trackpad menu`.

### Task 7: Real session, switch-over and measurements

**Files:** Create `scripts/measure.sh`, `docs/trial-results.md`, `README.md`. Modify in `~/.config`, on a branch `deskd-trial`: `hypr/pointer.lua`, `hypr/pointer_test.lua`, `waybar/scripts/hyprbar/control_popup.py`.

- [ ] **Step 1:** In `pointer_test.lua`, add `prefers_deskd_file` (both files exist: deskd's values win) and `falls_back_to_the_old_file`. Run `luajit hypr/pointer_test.lua`. Expected: the first fails.
- [ ] **Step 2:** Make `pointer.lua` read `~/.local/state/deskd/hypr/pointer.conf`, or the old path if that is missing. Run again. Expected: `OK`.
- [ ] **Step 3:** Point the "Mouse & trackpad" link in `control_popup.py` at `deskd open pointer`. The Python menu stays until Jake has used the new one.
- [ ] **Step 4:** In the running Hyprland, with `wtype` and `grim`: the card touches the bar, slides, takes keys, closes on Esc and a click outside, Settings opens it and Back returns. Check `hyprctl getoption input:sensitivity` after a change, and that deskd runs without `LD_PRELOAD`.
- [ ] **Step 5:** `measure.sh` compares a release build with the Python app holding only the pointer menu, and with the full Python app: memory (PSS), start until ready, `toggle` until the layer is mapped (20 times each, median), and rebuild time after touching `menu.rs` (debug and release). It finishes in about a minute.
- [ ] **Step 6:** Write the numbers to `docs/trial-results.md`, with what only the real machine can show: how it feels, and trackpad detection. Commit both repos. **Stop: Jake decides whether to go on.**
