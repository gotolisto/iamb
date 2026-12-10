# Add a snippet from a selected word (Windows desktop)

Status: draft, waiting for the owner's approval. Nothing but the throwaway spike is built.

## Intent

The owner wants to select any word in any app, right-click it, choose "Add snippet", and have
that word become the **abbreviation** of a new snippet, so a new abbreviation is made without
leaving the app they are typing in. They asked for it on the Windows desktop app, as a right-click.
(Why they want it beyond that was not said; the reading above is the request itself.)

## Goals

- Right-clicking a selected word shows an "Add snippet" chip right under the app's own context menu.
- Clicking it opens a small **New snippet** window with the word already in Abbreviation and the
  cursor in Content. Saving makes the snippet live at once.
- The same window opens from a hotkey and from the tray menu ("C"), for apps where the chip cannot
  appear.

## Non-goals

- macOS and Android. Android already has a text-menu entry (`TextMenuActivity`, `PROCESS_TEXT`);
  an "Add snippet" entry there is a separate, small request.
- A row *inside* the app's own menu (see Approaches).
- Choosing a folder, tags or rich content in the new window (a link opens the full editor).

## Anti-goals (a failure even if it works)

- Anything that slows a right-click, or a menu that closes, flickers or loses focus because of us.
- Reading any text when the user did not right-click (or press the hotkey).
- Selected text stored, logged, or sent anywhere before the user clicks the chip or presses the hotkey.
- The chip in password fields, excluded apps, or lambexpand's own windows.

## Constraints from the project

- ADR-0001: only the service sees input; only the UI host owns windows. The UI host forbids `unsafe`
  (workspace lint), so Win32 hooks and UI Automation live in `iamb-platform-windows`, run by the service.
- ADR-0010: the mouse hook only observes. It never blocks or swallows a click.
- ADR-0012: typed text and user values are `Sensitive`, never logged, never in IPC bodies, except as
  the ADR allows. Selected text is the same kind of material. **This design needs a short new ADR
  (or an amendment) saying: the selection is read only on an explicit right-click or hotkey, is held
  in memory, and crosses IPC once, on the user's click, to open the window.** The owner approves ADRs.
- An abbreviation has no whitespace or control characters and is 1 to 64 characters
  (`Abbreviation::new`, `iamb-core/src/model.rs`).

## Approaches considered

1. **Companion chip under the menu (chosen).** A separate small window next to the app's menu. Works
   with classic and modern menus because it does not touch them. Costs: it is not a row inside the
   menu, and it needs the app to expose its selection (UI Automation) to appear.
2. **Inject into each app to add a menu row.** Rejected: antivirus flags it, it breaks per app, and
   the Windows 11 Notepad menu in the owner's screenshot is not a classic menu.
3. **Hotkey and tray only.** Works everywhere, but is not a right-click. Kept as the fallback ("C")
   because it shares the New snippet window.

The owner chose 1 plus 3, spike first.

## What the spike showed

`spikes/menu-chip/` (throwaway; delete it when the feature is built). The owner ran it on Windows and
reports the chip appears on a right-click and works. **Not yet seen:** the console log, so which apps
were tried, whether the click reached the chip's window or only the hook, and the selection read times
are unconfirmed. Design consequence taken regardless: the click is detected by the mouse hook, which sees it
even when the menu swallows it.

How the spike did it, to be kept unless the builder finds better:
- On right-button down, a worker thread reads the focused control's selection through UI Automation
  `TextPattern`, before the menu can take the focus.
- After button up and about 220 ms, the menu is the small top-level window with a corner at the cursor.
  The chip goes below it, flips above if there is no room, and sits above the cursor if no menu is found.
- The chip is topmost and never activates. It goes away on a click elsewhere, when the menu closes,
  or after 10 seconds.

## Behaviour (my calls unless marked as the owner's)

- **When the chip shows:** the selection, trimmed, is one word of 1 to 64 characters with no whitespace
  or control characters. Otherwise no chip.
- **Where it is skipped:** secure fields, excluded apps, lambexpand's own windows, and when the
  setting is off.
- **Setting:** "Show 'Add snippet' on right-click", on by default (the feature is useless otherwise).
- **New snippet window:** a compact panel in the upper third of the display like the palette and form
  panels, built on the same panel mechanism: Abbreviation (prefilled), Content (focused, multi-line),
  Save, Cancel, "Open in library" link. Ctrl+Enter saves, Enter in Abbreviation moves to Content, Esc
  cancels. After saving, a notice says it is saved.
- **Word is already an abbreviation:** the window opens that snippet for editing instead of making a
  duplicate. Abbreviations that differ only by case follow ADR-0033.
- **Invalid or taken abbreviation:** the window opens anyway with the reason shown beside the field.
- **Hotkey and tray:** a new setting beside `palette_hotkey`, and a tray entry "New snippet from
  selection". Selection by UI Automation, then, if the app exposes none, by a copy with the clipboard
  restored (the existing paste code). If there is still no text, the window opens empty.

## Testing

- The decisions (when to show, which text, existing abbreviation) are plain functions, tested on the
  mock platform.
- The mouse hook, menu finding and chip are Windows-only. They are tested with an end-to-end test on
  the Windows CI runner where one can run, and by a manual run on a real PC for apps that CI cannot
  have (browsers, Word, Notepad on Windows 11).
- The time from right-click to a visible chip is measured and recorded; the spike's 220 ms wait is a
  starting point, not a target.

## Left to the builder

IPC messages and their `Sensitive` handling; whether the chip is drawn by the service or by the UI
host (the privacy constraint above must hold either way); window sizes and exact copy; the default
hotkey (check it against the existing ones); DPI and multi-monitor details; the timing of the menu
search; the name of the setting.
