# Add a snippet from a selected word: Implementation Plan (milestone 1)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On Windows, right-clicking a selected word shows an "Add snippet" chip under the app's menu; clicking it (or pressing a shortcut) opens the library editor on a new snippet whose abbreviation is that word.

**Architecture:** The service owns input (ADR-0001): a new platform trait `SelectionAssist` (pure logic in `iamb-platform`, OS code in `iamb-platform-windows`, a fake in the mock) runs an observe-only mouse hook and a chip window, asks the service's privacy gate before reading any text, and hands the word to the service on click. The service sends one `SnippetFromSelection` event to the UI host only; the UI host opens the library editor (`LibraryRequest`) on a new draft, or on the existing snippet when the word is already an abbreviation.

**Tech Stack:** Rust 1.97 (workspace; `windows-sys` 0.61.2 with hand-declared COM in the Windows crate), Tauri 2 host, React/TypeScript/vitest front end.

**Spec:** `docs/superpowers/specs/2026-12-10-add-snippet-from-selection-design.md`. Reference code for the Windows part: `spikes/menu-chip/src/main.rs` (throwaway; deleted in Task 12). The owner ran it and reports the chip shows and works on a right-click.

## Scope of this plan (differences from the spec, found while reading the code)

- **Milestone 1 opens the existing library editor**, not the compact New snippet panel. The editor already has a folder picker, live abbreviation check and save, so the open question "which folder" does not block testing. The tray's "New snippet…" item already exists (`tray.rs`, `LibraryRequest::New`) and captures nothing, which is exactly the spec's tray behaviour: no tray work.
- **Deferred to a second plan, after the owner has tested:** the compact panel with the Folder dropdown (last-used folder), and the clipboard copy fallback of the shortcut. In this milestone the shortcut reads the selection through UI Automation only and opens an empty new draft when it finds none.

## Global Constraints

- An abbreviation has no whitespace or control characters and is 1 to 64 characters (`Abbreviation::new`, `iamb-core/src/model.rs`); the word is used exactly as selected, label = the word, the folder's abbreviation prefix is not applied.
- The mouse hook only observes: it never blocks or swallows a click (ADR-0010).
- Selected text is `Sensitive<String>` in process and `Secret<String>` on the wire; it is never logged, never in a diagnostic, never stored, crosses IPC once (on the click or the shortcut), and goes to the UI role only. The new ADR says so (Task 1).
- Privacy order: the focus verdict (secure field, excluded app, lambexpand's own window, unknown) is computed first; only on `SecureState::Normal` is any text read. Unknown fails closed.
- The chip is visible within 400 ms of the right-click; the selection read has a 200 ms timeout; a hung app must never delay the right-click.
- `iamb-platform-windows`: bindings only from `windows-sys` 0.61.2; every `unsafe` block is as small as the call with a `// SAFETY:` comment; no `Win32_Networking`, `Win32_NetworkManagement`, `Win32_System_RemoteDesktop`; a new namespace is added to both the feature list and the comment table in its `Cargo.toml`. `iamb-desktop` forbids `unsafe`.
- A new IPC request or event does not raise `PROTOCOL_VERSION`; it needs a name in `NAMES`, `name()`, `group()`, a golden sample and file (`IAMB_BLESS=1`).
- UI copy: sentence case, present tense, no exclamation marks, no "please", no "we"; "shortcut", not "hotkey"; buttons are verbs. Do not name other products anywhere (`cargo xtask banned-terms`).
- CI gates to pass locally (Linux): `cargo fmt --all -- --check`; `cargo clippy --workspace --exclude iamb-desktop --all-targets --locked -- -D warnings`; `cargo clippy -p iamb-platform-windows -p iamb-ipc --target x86_64-pc-windows-msvc --all-targets --locked -- -D warnings`; the same for `-p iamb-platform-macos --target aarch64-apple-darwin`; `cargo test --workspace --exclude iamb-desktop --locked`; `cargo xtask banned-terms`; in `apps/desktop`: `pnpm typecheck && pnpm test && pnpm build`.

## Review Focus

1. A selection that is several words, has a line break, or is longer than 64 characters: no chip (Task 2 test), and the shortcut opens an empty draft instead (Task 7 test).
2. Right-click or shortcut in a password field, an excluded app, lambexpand's own window, or a window whose state is unknown: nothing is read and nothing is sent (Task 7 tests).
3. No UI host connected, or the setting off: nothing is read (Task 7 tests).
4. A second right-click while a chip is showing, or right-clicks in quick succession: one chip at a time, the old one is gone (Task 3 test); a hung app does not stop later right-clicks from working (Task 11 constraint).
5. The word is already an abbreviation (any letter case the store treats as the same): the editor opens on that snippet, not a duplicate (Task 8 test).

---

### Task 1: ADR and doc status

**Files:**
- Create: `docs/decisions/0037-selection-read-on-explicit-action.md`
- Modify: `docs/decisions/README.md` (index row), `docs/superpowers/specs/2026-12-10-add-snippet-from-selection-design.md` (Status line: approved by the owner to build; milestone 1 opens the library editor; the compact panel and the copy fallback come in a second plan)

**Interfaces:** none (docs).

- [ ] **Step 1:** Write ADR-0037 in the existing format (`# ADR-0037: …`, `Status: proposed (owner asked to build it on 2026-12-12; approval of this record pending)`, then `**Context.**`, `**Decision.**` numbered, `**Consequences.**`, `**Rejected.**`). Decision items, copied from the spec's constraints: the selection is read only after a right-click on text or the shortcut; only after the service's focus verdict says `Normal`; held as `Sensitive`; never logged or stored; crosses IPC once, as `Secret`, to the UI role only; the mouse hook observes only. Rejected: injecting into other apps, reading the selection on every focus change.
- [ ] **Step 2:** Add the index row to `docs/decisions/README.md`, and update the spec's Status line as described.
- [ ] **Step 3:** Run `cargo xtask banned-terms`. Expected: passes.
- [ ] **Step 4: Commit** `docs: ADR-0037 reading a selection on an explicit action`.

---

### Task 2: Platform trait and pure logic (`iamb-platform`)

**Files:**
- Create: `crates/iamb-platform/src/selection.rs`
- Modify: `crates/iamb-platform/src/lib.rs` (`pub mod selection;` and re-exports in the style of its neighbours), `crates/iamb-platform/src/platform.rs` (add `SelectionAssist` to the `Platform` supertrait list and to the blanket impl), `docs/architecture.md` §5 (one row in the platform table)

**Interfaces — Produces** (all in `iamb_platform::selection`, re-exported at the crate root):

```rust
pub struct Point { pub x: i32, pub y: i32 }
pub struct Size { pub w: i32, pub h: i32 }
pub struct Rect { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }   // right/bottom exclusive
pub const CHIP_READ_TIMEOUT: Duration;   // 200 ms
pub const CHIP_MENU_WAIT: Duration;      // 220 ms (spike value, to be measured)
pub const CHIP_LIFETIME: Duration;       // 10 s
pub fn chip_word(selection: &str) -> Option<Sensitive<String>>;
pub fn chip_origin(menu: Option<Rect>, cursor: Point, chip: Size, work: Rect, gap: i32) -> Point;
pub fn pick_menu(candidates: &[Rect], cursor: Point, tolerance: i32, max: Size) -> Option<usize>;
pub fn rect_contains(r: Rect, p: Point) -> bool;
pub trait SelectionGate: Send + Sync { fn selection_allowed(&self) -> bool; }
pub trait SelectionSink: Send { fn chip_clicked(&mut self, word: Sensitive<String>); }
pub trait SelectionAssist: Send + Sync {
    fn watch_selection(&self, gate: Arc<dyn SelectionGate>, sink: Box<dyn SelectionSink>) -> Result<()>;
    fn unwatch_selection(&self) -> Result<()>;
    fn read_selection(&self) -> Result<Option<Sensitive<String>>>;   // the focused control's selection, None when it has none
}
```

(`Result` is the crate's existing platform result. `chip_word` uses `iamb_core::model::Abbreviation::new`.)

- [ ] **Step 1: Write failing tests** in `selection.rs` `#[cfg(test)]`, named and asserting:
  - `chip_word_accepts_one_word`: `"desing"` → `Some("desing")`; `"  desing\n"` → `Some("desing")`.
  - `chip_word_refuses_what_is_not_an_abbreviation`: `""`, `"   "`, `"two words"`, `"a\tb"`, `"line\nbreak"`, `"nul\u{0}"` → `None`.
  - `chip_word_length_limit`: 64 × `'a'` → `Some`, 65 × `'a'` → `None`; 64 × `'é'` → `Some` (counts characters, not bytes).
  - `chip_origin_goes_below_the_menu`: menu `(100,100,300,400)`, cursor `(100,100)`, chip `250x34`, work `(0,0,1920,1080)`, gap 4 → `(100, 404)`.
  - `chip_origin_flips_above_when_there_is_no_room`: menu `(100,800,300,1070)` → `(100, 762)`.
  - `chip_origin_without_a_menu_sits_above_the_cursor`: cursor `(500,500)` → `(500, 462)`.
  - `chip_origin_stays_on_screen`: menu left `1800` → x `1670`; a result above the work top is clamped to `work.top`.
  - `pick_menu_takes_the_topmost_candidate_with_a_corner_at_the_cursor`: two matching rects → index 0; works for the top-right corner (a menu flipped at the right edge).
  - `pick_menu_ignores_far_and_oversized_windows`: a full-screen rect, and a rect 200 px from the cursor → `None`.
  - `rect_contains_is_half_open`: left/top inside, right/bottom outside.
- [ ] **Step 2:** Run `cargo test -p iamb-platform selection`. Expected: FAIL (module missing).
- [ ] **Step 3: Implement** the items above in `selection.rs`; `chip_word` trims and returns `None` unless `Abbreviation::new` accepts the trimmed text. `chip_origin`: below the menu if it fits in `work`, else above; with no menu above the cursor; then clamp into `work`. `pick_menu`: first candidate (input order is topmost first) at least 40×20 and at most `max`, with any corner within `tolerance` of the cursor on both axes. Add the trait to `Platform` in both places; add the doc row.
- [ ] **Step 4:** Run `cargo test -p iamb-platform selection` → PASS. (The crate's doc tests and `tests/lints.rs` must still pass: `cargo test -p iamb-platform`.) The mock, macOS and Windows platforms do not implement the trait until Tasks 3 and 4, so commit Tasks 2–4 together.
- [ ] **Step 5:** Continue to Tasks 3 and 4 before committing.

---

### Task 3: Mock implementation

**Files:**
- Modify: `crates/iamb-platform/src/mock/mod.rs` (state in `Desk`, the trait impl, scripting helpers), `crates/iamb-platform/src/mock/tests.rs`

**Interfaces — Consumes:** Task 2. **Produces** (scripting helpers on `MockPlatform`, used by Task 7's tests):

```rust
pub fn set_selection(&self, token: &FocusToken, text: Option<&str>);
pub fn right_click(&self) -> bool;     // runs the gate; true when a chip is now showing
pub fn chip_word(&self) -> Option<String>;   // the word on the showing chip, test-only exposure
pub fn click_chip(&self) -> bool;      // delivers `chip_clicked` once and hides the chip; false when none showing
pub fn dismiss_chip(&self);            // a click elsewhere / the menu closing
```

- [ ] **Step 1: Write failing tests** in `mock/tests.rs`:
  - `right_click_on_a_word_shows_the_chip`: selection `"desing"` in the focused window → `right_click()` true, `chip_word() == Some("desing")`.
  - `right_click_without_a_selection_shows_no_chip`, `right_click_on_several_words_shows_no_chip`.
  - `a_closed_gate_reads_nothing`: a gate returning `false` → `right_click()` false and the selection was not read (count reads with a counter on the mock: `selection_reads() == 0`).
  - `click_chip_delivers_the_word_once`: sink receives `"desing"`; a second `click_chip()` is false.
  - `a_second_right_click_replaces_the_chip`: select `"aaa"`, right-click, select `"bbb"`, right-click → `chip_word() == Some("bbb")`.
  - `read_selection_returns_the_focused_windows_selection`; `unwatch_selection_stops_the_chip`.
- [ ] **Step 2:** `cargo test -p iamb-platform mock` → FAIL.
- [ ] **Step 3: Implement** `SelectionAssist for MockPlatform`: a per-window selection map and a read counter in `Desk`; `watch_selection` stores gate and sink (error if already watching); `right_click` asks the gate, reads the focused window's selection, applies `chip_word`, replaces any chip. Update the module docs' "does not model" list (selections now are).
- [ ] **Step 4:** `cargo test -p iamb-platform` → PASS.

---

### Task 4: macOS and Windows stubs

**Files:** Modify `crates/iamb-platform-macos/src/lib.rs` (and its module layout table); modify `crates/iamb-platform-windows/src/lib.rs` (a temporary `impl SelectionAssist for Platform`, replaced by the real module in Task 10).

**Interfaces — Consumes:** Task 2.

- [ ] **Step 1:** Implement `SelectionAssist` for the macOS platform the way its other unfinished modules answer: `Err(PlatformError::Unsupported(..))` from all three methods, following the style at the top of that file. Do the same, as a temporary stub, for the Windows `Platform`, so every commit builds for both OSes.
- [ ] **Step 2:** `rustup target add x86_64-pc-windows-msvc aarch64-apple-darwin`, then the two cross-target clippy commands from Global Constraints. Expected: both pass.
- [ ] **Step 3: Commit** Tasks 2–4: `Platform: SelectionAssist trait, pure chip logic, mock and OS stubs`.

---

### Task 5: IPC event

**Files:**
- Modify: `crates/iamb-ipc/src/messages.rs` (`EventBody`, `EventBody::NAMES`, `name()`, `group()`), `crates/iamb-ipc/src/protocol.rs` (the doc table row for added messages; no version bump), `crates/iamb-ipc/tests/golden.rs` (sample), `crates/iamb-ipc/tests/golden/event_snippet_from_selection.json` (blessed)

**Interfaces — Produces:**

```rust
EventBody::SnippetFromSelection { word: Option<Secret<String>> }   // topic "snippet_from_selection"; group Forms (UI role only); None = no selection found
```

- [ ] **Step 1: Write failing tests**: add the sample to `golden.rs` (the existing `every_message_name_has_a_sample` and `every_message_matches_its_golden_file_and_round_trips` then fail); add `snippet_from_selection_reaches_only_the_ui` asserting `Role::Ui.may_call(group)` is true and `Role::Cli.may_call(group)` and `Role::Sync.may_call(group)` are false; add `snippet_from_selection_debug_prints_only_the_name` (the `Debug` output contains no sample word).
- [ ] **Step 2:** `cargo test -p iamb-ipc` → FAIL.
- [ ] **Step 3: Implement** the variant (`NAMES` becomes length 10), `name()`, `group()` = the group of `PaletteRequested`, the protocol doc row. Run `IAMB_BLESS=1 cargo test -p iamb-ipc --test golden` to write the golden file; read it to confirm it holds a placeholder word only.
- [ ] **Step 4:** `cargo test -p iamb-ipc` → PASS; `cargo clippy -p iamb-ipc --target x86_64-pc-windows-msvc --all-targets --locked -- -D warnings` passes.
- [ ] **Step 5: Commit** `IPC: SnippetFromSelection event`.

---

### Task 6: Two settings in the desktop host

**Files:**
- Modify: `apps/desktop/src-tauri/src/settings.rs` (`SERVICE_KEYS`), `apps/desktop/src/library/settings/api.ts` (`SERVICE_KEYS`), `apps/desktop/src/library/settings/model.ts` (section map), `apps/desktop/src/library/settings/GeneralSection.tsx` (the switch), `apps/desktop/src/library/settings/ShortcutsSection.tsx` (the `SHORTCUTS` entry), `apps/desktop/src-tauri/tests/settings.rs`, `apps/desktop/src/library/settings/SettingsView.test.tsx`, `docs/ux/spec.md` (settings tables, ~l.710)

**Interfaces — Produces** (service keys, strings in the settings table): `add_snippet_chip` (absent = on, `"off"` = off); `add_snippet_hotkey` (a chord, like `palette_hotkey`; unset until set).

- [ ] **Step 1: Write failing tests**: `fn persists_add_snippet_chip() { persists("add_snippet_chip", "off"); }` and `fn persists_add_snippet_hotkey() { persists("add_snippet_hotkey", "Ctrl+Alt+S"); }` in `tests/settings.rs`; the `"add_snippet_chip"` and `"add_snippet_hotkey"` cases in `SettingsView.test.tsx` copied from the `ui.expansion_sound` and `reopen_form_hotkey` cases. `every_settings_key_has_a_persistence_test` must stay the guard.
- [ ] **Step 2:** `cd apps/desktop && pnpm test -- settings` → FAIL.
- [ ] **Step 3: Implement** the keys in both lists, the model map (`add_snippet_chip: "general"`, `add_snippet_hotkey: "shortcuts"`), a switch row in `GeneralSection` reading `values["add_snippet_chip"] !== "off"` and saving `on ? null : "off"` (label "Show “Add snippet” when I right-click a word", help "Only for a selected word. Never in password fields."), and a `SHORTCUTS` entry (label "Add snippet from selection", help "Select a word, then use this shortcut to make it an abbreviation."). Add both keys to the `docs/ux/spec.md` tables.
- [ ] **Step 4:** `pnpm typecheck && pnpm test` → PASS. If the desktop crate builds here (install the libraries listed in `apps/desktop/README.md` once), also run `cargo test -p iamb-desktop --test settings --locked` → PASS; otherwise say so in the commit message and leave that run to CI.
- [ ] **Step 5: Commit** `Settings: add_snippet_chip and add_snippet_hotkey`.

---

### Task 7: Service wiring

**Files:**
- Create: `crates/iamb-service/src/worker/selection.rs`, `crates/iamb-service/tests/add_snippet.rs`
- Modify: `crates/iamb-service/src/worker/mod.rs` (`ADD_SNIPPET_HOTKEY`, `HOTKEY_SETTINGS`, start/stop, `mod selection;`), `crates/iamb-service/src/worker/engine.rs` (the `Routed::Hotkey` arm)

**Interfaces — Consumes:** Tasks 2, 3, 5, 6. **Produces:**

```rust
pub const ADD_SNIPPET_HOTKEY: iamb_platform::HotkeyId = iamb_platform::HotkeyId(4);   // HOTKEY_SETTINGS becomes [(&str, HotkeyId); 4] with ("add_snippet_hotkey", ADD_SNIPPET_HOTKEY)
pub(crate) struct Gate { /* Arc<Shared> */ }      // impl SelectionGate
pub(crate) fn announce(shared: &Shared, word: Option<Sensitive<String>>);   // allow_foreground(ui_pid), then broadcast SnippetFromSelection
pub(crate) fn on_shortcut(shared: &Arc<Shared>);   // spawns the short-lived thread described below
```

- [ ] **Step 1: Write failing tests** in `tests/add_snippet.rs`, using the mock platform, the worker harness and a connected UI client exactly as `tests/shortcuts.rs` does; every test names its assertion:
  - `the_chip_click_sends_the_word_to_the_ui`: selection `"desing"`, `mock.right_click()`, `mock.click_chip()` → the UI client receives `SnippetFromSelection { word: Some("desing") }`.
  - `the_shortcut_sends_the_selected_word`: set `add_snippet_hotkey`, selection `"desing"`, `mock.press_chord(..)` → the event with the word.
  - `the_shortcut_with_no_selection_sends_an_empty_request` (`word: None`) and `the_shortcut_with_several_words_sends_an_empty_request`.
  - `a_password_field_reads_nothing`: `mock.set_security(token, FieldSecurity::Secure)` → `right_click()` false, `selection_reads() == 0`, and the shortcut sends no event. Same for an excluded app (add it to the exclusion setting) and for the service's own window (`own: true`), and `unknown_focus_reads_nothing` (`FieldSecurity::Unknown(..)`).
  - `no_ui_host_connected_reads_nothing`, and `the_chip_setting_off_shows_no_chip` (`add_snippet_chip` = `"off"`; the shortcut still works).
  - `the_cli_does_not_hear_it`: a CLI client receives nothing.
  - `stopping_the_worker_stops_the_watch`: after stop, `right_click()` is false.
- [ ] **Step 2:** `cargo test -p iamb-service --test add_snippet --locked` → FAIL.
- [ ] **Step 3: Implement.** `Gate::selection_allowed`: false when `add_snippet_chip` is `"off"` in `shared.view.get().settings` or no UI host is connected; else `platform.focus_now()`, then `platform.secure_state(&token, SECURE_STATE_TIMEOUT)`, then `iamb_platform::verdict(&app, field, excluded, test_field)` (the same computation as `worker/threads.rs` `focus()`), true only for `SecureState::Normal`. Start with `platform.watch_selection(Arc::new(Gate), Box::new(Sink))` next to `watch_session`; an `Err` is logged as a warning and never stops the worker (macOS answers Unsupported). Stop with `unwatch_selection` beside `unwatch_session`. The shortcut arm in `engine.rs` must not block the engine thread: `on_shortcut` spawns one named thread `iamb-selection` per press (skipped while another is running); it runs the gate, then `read_selection()`, then `chip_word`, then `announce`. Nothing in this module may format the word into a log line or diagnostic.
- [ ] **Step 4:** `cargo test -p iamb-service --locked` → PASS (including `shortcuts.rs`, whose hotkey-name loop now covers the new key).
- [ ] **Step 5: Commit** `Service: add-snippet shortcut and chip gate`.

---

### Task 8: UI host opens the editor

**Files:**
- Create: `apps/desktop/src-tauri/src/snippet_from_selection.rs`
- Modify: `apps/desktop/src-tauri/src/palette.rs` (`LibraryRequest::NewAbbreviated`, its `Debug`), `apps/desktop/src-tauri/src/lib.rs` (`mod`), `apps/desktop/src-tauri/src/app/mod.rs` (`Sink::service_event` calls the new module), `apps/desktop/src-tauri/src/contract.rs` (`forward` treats the event as not for the front end; keep `the_command_lists_agree` and the events test passing)

**Interfaces — Produces:**

```rust
// palette.rs
LibraryRequest::NewAbbreviated { abbreviation: String }   // serde kind "new_abbreviated"; Debug prints "<redacted>"
// snippet_from_selection.rs
pub fn request_for(word: Option<&str>, existing: Option<&str>) -> LibraryRequest;   // existing = the id of the snippet the word already is
pub fn service_event(ui: &Ui, event: &EventBody);   // on SnippetFromSelection: library::check(...) off the event thread, then palette_panel::to_library
```

- [ ] **Step 1: Write failing tests**:
  - `request_for_no_word_is_an_empty_new_draft`: `request_for(None, None) == LibraryRequest::New { label: String::new() }` (what the tray does).
  - `request_for_a_new_word`: `request_for(Some("desing"), None) == NewAbbreviated { abbreviation: "desing".into() }`.
  - `request_for_an_existing_abbreviation_shows_it`: `request_for(Some("desing"), Some("abc")) == Show { id: "abc".into() }`.
  - In `palette.rs` tests: `new_abbreviated_serialises_as_its_kind` (`{"kind":"new_abbreviated","abbreviation":"x"}`) and `new_abbreviated_debug_hides_the_word`.
- [ ] **Step 2:** `cargo test -p iamb-desktop --lib snippet_from_selection --locked` → FAIL (needs the webview libraries; install them as in `apps/desktop/README.md` if absent, and say in the commit message if it still cannot build here).
- [ ] **Step 3: Implement.** The existing-abbreviation check calls `library::check(bridge, word, "delimiter", None, None)` (insensitive, the store's default) and uses its `conflict` as `existing`; any error falls back to `NewAbbreviated` (the editor's own live check still flags a clash). Do not log the word.
- [ ] **Step 4:** `cargo test -p iamb-desktop --locked` and `cargo clippy -p iamb-desktop --all-targets --locked -- -D warnings` → PASS, if buildable; else leave to CI.
- [ ] **Step 5: Commit** `Desktop host: open the editor for a selected word`.

---

### Task 9: Front end: the draft from a word

**Files:**
- Modify: `apps/desktop/src/palette/api.ts` (`LibraryRequest`, `isLibraryRequest`), `apps/desktop/src/palette/api.test.ts`, `apps/desktop/src/library/usePaletteRequests.ts` and `.test.tsx`, `apps/desktop/src/library/Library.tsx` (and the Library test file that already tests `newLabelled`; find it with `grep -rl newLabelled apps/desktop/src`)

**Interfaces — Consumes:** Task 8's JSON shape. **Produces:** `LibraryRequest` gains `{ kind: "new_abbreviated"; abbreviation: string }`; `PaletteRequestHandlers` gains `onNewAbbreviated: (abbreviation: string) => void`.

- [ ] **Step 1: Write failing tests**: `isLibraryRequest({ kind: "new_abbreviated", abbreviation: "a" })` is true and `isLibraryRequest({ kind: "new_abbreviated" })` is false; `runs onNewAbbreviated once the library is ready` and `waits for the folders before opening the draft` in `usePaletteRequests.test.tsx`; in the Library test, `a selected word opens a draft with that abbreviation`: the editor shows the word in Abbreviation, the word as Label, an empty Content, and the folder's prefix is not added.
- [ ] **Step 2:** `cd apps/desktop && pnpm test -- palette library` → FAIL.
- [ ] **Step 3: Implement** `newAbbreviated` in `Library.tsx` next to `newLabelled` (same target-folder rule, same defaults for trigger and case mode, `abbreviation` = the word exactly, `label` = the word) and wire it in the `usePaletteRequests` call.
- [ ] **Step 4:** `pnpm typecheck && pnpm test && pnpm build` → PASS.
- [ ] **Step 5: Commit** `Library: a new draft from a selected word`.

---

### Task 10: Windows: reading the selection

**Files:**
- Create: `crates/iamb-platform-windows/src/selection.rs` (module root, with the `SelectionAssist` impl), `crates/iamb-platform-windows/src/selection/uia_text.rs`, `crates/iamb-platform-windows/tests/selection_e2e.rs`
- Modify: `crates/iamb-platform-windows/src/lib.rs` (module list and layout table), `crates/iamb-platform-windows/Cargo.toml` only if a namespace is missing (none expected: `Win32_UI_Accessibility` and `Win32_System_Com` are present)

**Interfaces — Consumes:** Task 2. **Produces:** `impl SelectionAssist for Platform` where `read_selection` returns the focused control's first selection range text (max 512 characters) as `Sensitive<String>`; `Ok(None)` when the focused element has no text pattern or an empty selection; it never takes longer than `CHIP_READ_TIMEOUT` (the work runs on a helper thread and the caller waits with `recv_timeout`). `watch_selection` and `unwatch_selection` keep the stub's `Err(Unsupported)` until Task 11; this task replaces Task 4's temporary stub in `lib.rs` with the module's impl.

- [ ] **Step 1: Write the test** `reads_the_selection_of_an_edit_control` in `tests/selection_e2e.rs` (`#![cfg(windows)]`, helpers from `listener_support.rs`, `skip(why)` when there is no desktop): create a top-level window with an `EDIT` child holding `"desing"`, focus it, select all with `EM_SETSEL`, call `Platform::new().read_selection()` and expect `Some("desing")`; a second test `an_empty_selection_reads_none`.
- [ ] **Step 2:** Cross-check: `cargo clippy -p iamb-platform-windows --target x86_64-pc-windows-msvc --all-targets --locked -- -D warnings`. (The test itself runs on the Windows CI leg; it cannot run on Linux.)
- [ ] **Step 3: Implement** `uia_text.rs` the way `focus/uia.rs` does: hand-declared vtables, with a doc table of the indices used and a `// SAFETY:` comment per call. The sequence is in the spike (`read_selection` in `spikes/menu-chip/src/main.rs`): `IUIAutomation::GetFocusedElement` → `IUIAutomationElement::GetCurrentPattern(UIA_TextPatternId = 10014)` → `IUIAutomationTextPattern::GetSelection` → `IUIAutomationTextRangeArray::get_Length` / `GetElement(0)` → `IUIAutomationTextRange::GetText(512)` (free the BSTR with `SysFreeString`; release every interface). Check every vtable index against `UIAutomationClient.h` and against the indices already in `focus/uia.rs` before use; the expected ones are IUIAutomation 8 (`GetFocusedElement`), IUIAutomationElement 16 (`GetCurrentPattern`), IUIAutomationTextPattern 5 (`GetSelection`), IUIAutomationTextRangeArray 3 and 4, IUIAutomationTextRange 12 (`GetText`). Call `CoInitializeEx` on the helper thread as the focus code does.
- [ ] **Step 4:** Clippy cross-check passes. Commit `Windows: read the selection through UI Automation`.

---

### Task 11: Windows: the right-click hook and the chip

**Files:**
- Create: `crates/iamb-platform-windows/src/selection/hook.rs` (observe-only `WH_MOUSE_LL` on its own thread with a message loop), `.../menu.rs` (`EnumWindows` candidates → `iamb_platform::selection::pick_menu`), `.../chip.rs` (the topmost, never-activating window and its painting)
- Modify: `crates/iamb-platform-windows/src/selection.rs` (real `watch_selection` / `unwatch_selection`), `crates/iamb-platform-windows/Cargo.toml` (add `Win32_UI_HiDpi` to the feature list **and** its comment-table row: thread DPI awareness for the chip thread), `crates/iamb-platform-windows/tests/selection_e2e.rs`

**Interfaces — Consumes:** Tasks 2 and 10. **Produces:** `watch_selection` starts the thread; a second call returns `Err` until `unwatch_selection`; `unwatch_selection` removes the hook, destroys the chip window and joins the thread, and is safe to call twice.

- [ ] **Step 1: Write the tests** (Windows leg only, `skip(why)` without a desktop): `watch_and_unwatch_leave_no_hook` (watch, unwatch, unwatch again: all `Ok`; watch again: `Ok`) and `a_second_watch_is_refused`.
- [ ] **Step 2: Implement**, porting the spike's behaviour with these fixed rules:
  - The hook callback only reads the event, posts to the chip thread and calls `CallNextHookEx`: it never blocks, waits or swallows (ADR-0010).
  - On right-button down: start a reader thread; it asks `gate.selection_allowed()` first and reads nothing when that is false; then `read_selection()` and `chip_word`; the caller waits at most `CHIP_READ_TIMEOUT`, and at most four abandoned readers may be outstanding before new right-clicks are skipped (so one hung app does not end the feature).
  - After button up plus `CHIP_MENU_WAIT`: collect visible top-level windows of other processes in z-order, build `Vec<Rect>`, `pick_menu(.., tolerance = 24 px scaled, max = 700×1000 scaled)`, then `chip_origin(.., chip 250×34 scaled, gap 4 scaled)` against the monitor work area under the cursor, and show the chip with `SWP_NOACTIVATE`, `WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, `MA_NOACTIVATE`; text `Add snippet “word”` (word cut to 18 characters with an ellipsis for display only).
  - The hook decides the click: left-button down inside the chip (`rect_contains`) calls `sink.chip_clicked(word)` once, hides the chip and drops the word; any other button-down, the menu window going away, a new right-click, or `CHIP_LIFETIME` hides it. If the chip window also receives the click, the sink still fires once.
  - The word is held only as `Sensitive<String>` in the chip state and is dropped on hide; nothing is printed or logged (no `println!`, no log line with the word).
  - Every `unsafe` block carries a `// SAFETY:` comment.
- [ ] **Step 3:** `cargo clippy -p iamb-platform-windows --target x86_64-pc-windows-msvc --all-targets --locked -- -D warnings` and `cargo clippy -p iamb-platform-windows --features probe --target x86_64-pc-windows-msvc --all-targets --locked -- -D warnings` → pass.
- [ ] **Step 4: Commit** `Windows: right-click chip for a selected word`.

---

### Task 12: Whole-branch checks and cleanup

**Files:** Delete `spikes/menu-chip/`; modify the design doc's "What the spike showed" to say the spike is removed and where its logic went.

- [ ] **Step 1:** Run every command in Global Constraints "CI gates". Expected: all pass (desktop crate tests only if the webview libraries are present; say which were not run).
- [ ] **Step 2:** `cargo test --workspace --exclude iamb-desktop --locked`. Expected: pass (Windows-only tests are compiled out on Linux).
- [ ] **Step 3:** `grep -rn "println!\|eprintln!" crates/iamb-platform-windows/src/selection*` and a search for the word variable in log calls: nothing prints the selection.
- [ ] **Step 4: Commit** `Remove the menu chip spike`.

---

### Task 13: Build for testing

**Files:** none.

- [ ] **Step 1:** `git push`, then start the installer build on the branch: `gh api -X POST repos/gotolisto/iamb/actions/workflows/ci.yml/dispatches -f ref=claude/admiring-bardeen-hk27x9 -F 'inputs[installers]=true'`. Find the run with `gh api repos/gotolisto/iamb/actions/runs?branch=claude/admiring-bardeen-hk27x9&per_page=5` and report its address. The unsigned Windows installer comes as the artifact `installer-windows` (a zip; the installer is inside), about 30–60 minutes.
- [ ] **Step 2:** Give the owner this checklist for the Windows PC: install, turn on the shortcut in Settings, then (a) select a word in Notepad (Windows 11), right-click: the chip shows under the menu, click it: the library opens on a new snippet with that word; (b) repeat in Edge or Chrome and Word; (c) a password field: no chip; (d) select two words: no chip; (e) press Esc on the menu: the chip goes away; (f) right-click a word that is already an abbreviation: that snippet opens; (g) the shortcut with a word selected, and with nothing selected; (h) the setting "Show “Add snippet”…" off: no chip. Ask them to report which apps show no chip.
