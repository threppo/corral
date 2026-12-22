# Named Ranges: design spec

Status: approved by the owner 2026-12-21; phase 1 merged 2026-12-21; phase 2 merged 2026-12-21; phase 3 built 2026-12-22 (section 9). Extends `ranges-dock-clearview-spec.md` section 3.
Date: 2026-12-21
Author: Claude Code (Opus 5.6)

Tags: **[code]** read in the source on master 803659b. **[unknown]** must be tested first.

This replaces a draft for "Modes", a second system for switching sets of Corrals. The owner pointed out that Ranges
already do that. Dropped with it: positions per Mode, and showing a Corral in some Ranges but not all.

## 1. Goal

- Give a Range a name: "Gaming" instead of "Range 2".
- Go straight to a named Range with a shortcut.
- Go to it when a chosen app starts, and back when the app closes.

Not included: a look per Range, or keeping other Ranges private. **A Range is not a privacy screen.** Swiping still reaches
the others, and Find still searches all of them. Both could come later (section 7).

## 2. Model

```text
Layout.ranges: [ { number, name, shortcut?, apps[] } ]     only named Ranges have an entry
```

- Names are 1 to 32 characters and unique, ignoring case. Unnamed Ranges still read "Range 2"; typing that label removes the name.
- Only a named Range can have a shortcut or apps. Clearing the name removes both.
- **A named Range is kept while empty.** Corral deletes empty Ranges today **[code]** (`pages_prune`). Named numbers now
  go into `plan_prune`'s `protected` list, which exists but is always passed empty **[code]**, and into `pages_numbers`, so they
  also survive a restart.
- When other Ranges are deleted, or old negative numbers are lifted, entries are renumbered in the same step as Corrals
  and loose icons.
- The limit stays at 8 Ranges, and Corral still starts on the first one.
- Bad data never blocks a layout: a broken entry is skipped, and of two entries with one number or name the first wins.
- v0.3 ignores the new key, so opening the layout there loses the names but no Corrals or positions.

**Undo.** History restores whole layouts, including Range numbers **[code]**. Names must come from the same step, or
"Gaming" could end up on the wrong Range. So `ranges` is restored with the arrangement (`merge_restored` does not keep the
live one), and every name, shortcut or app edit is its own undo step, "Edit Range". Undo, redo and backup restore then
register the shortcuts again and forget any pending return (section 5).

## 3. Where names appear

- **Desktop and tray menu:** `Ranges >` lists them with a check on the current one, then `New Range...`, `Rename this Range...`
  and `Range settings`. `New Range...` asks for a name and adds an empty Range at the end. Until now the only way to add one was
  dragging a Corral to the edge.
- **Corral and Gate menu:** `Move to Range >`, next to "Show on every Range". A tab set moves as one. It is an undo step.
- **Find:** `>gaming` gives "Switch to Gaming", and results read "Launchers · Gaming".
- **Settings > Ranges:** one row per Range with name, shortcut and apps. `Edit...` on an unnamed Range asks for a name; on a
  named one it opens a menu with `Rename...` and the shortcuts.
- **Range dots:** after a switch, an add or a removal, a pill with one dot per Range shows near the bottom centre of the main
  screen's work area for 1.2 s, the current dot in the accent colour, with the Range's name beside them if it has one. It
  is click-through, sits at desktop level (never above apps) and is not shown with a single Range. Sizes and fades follow
  section 3.6 of the Ranges spec. The owner turned dots down on 2026-10-22 and asked for them on 2026-12-21.

Settings is a separate process and does not write the layout. It sends a nonce-checked request, the `EditRange` action of
`desk_setup_request` **[code]**, with the Range's number and old name. The engine refuses it if they no longer match, because Ranges may have
been renumbered meanwhile.

**Fix in the same phase:** Find builds its Range commands from Corrals only and always lists at least two **[code]**
(`collect_commands`). With one Range it offers a "Switch to Range 2" that does nothing, and a Range holding only loose icons
can be missing. It should use `pages_count()` and leave out the current Range.

## 4. Shortcuts

- Checked by `validate_combo` and registered with `RegisterHotKey`, like Find Anything **[code]**.
- Refused if it matches another Range, a Glance shortcut, Find (`Ctrl+Alt+F`) or Quit (`Ctrl+Alt+Shift+Q`). If another
  program owns it, Settings says so next to the field.
- Settings offers `Ctrl+Alt+1` to `8` and the same with Shift. No letters: Ctrl+Alt is AltGr, which types Polish letters.
- Registered only while Ranges and Corral are on. One that another program holds is tried again every 2 s.
- Ignored during a drag or resize, and while a name is being typed on the desktop. It does nothing if that Range is already showing.
- It works like any other manual switch, including the "Show hidden icons when you change Range" setting.

## 5. App triggers

**Start.** When a listed app comes to the front for the first time, Corral remembers the current Range and switches.
**End.** When the app closes, Corral waits 3 seconds, in case it is restarting, and goes back.

- **The user wins.** Any manual switch forgets the return. The app does not trigger again until it is closed and reopened.
- **Several apps:** the newest wins. When it closes, Corral goes to the Range of the newest one still running, or back to
  where it all began.
- **Matching:** exe file name, ignoring case, because full paths change when apps update.
- **How:** the foreground hook Corral already has **[code]**, then a wait on the process handle. There is no polling.
  A process is identified by id plus creation time.
- **Clear view stays on.** `page_to` ends Clear view when "Show hidden icons" is on **[code]**. A trigger must not bring back a
  desktop the user hid, so `page_to` gets a cause: manual or app.
- **Full-screen apps:** triggers do not use `desk_gate`, which refuses during full screen **[code]**. The switch is instant
  there, since nobody sees the slide.
- **Waiting:** during a drag, an open menu, a rename or a display change, the switch waits. Only the newest one is kept.
- **Not saved:** after Corral restarts, a running app triggers the next time it comes to the front.
- Remembered Ranges are renumbered when Ranges are deleted.

**[unknown]** Test before building the rest of this phase:

1. Elevated apps and games with anti-cheat may refuse the wait handle. If so, check only that process every 5 seconds.
2. Store apps may report `ApplicationFrameHost.exe` instead of their own name. If so, version 1 supports desktop apps
   only and Settings says so.

## 6. Build order and tests

| Phase | Contents | Main files |
| --- | --- | --- |
| 1 | Names, keeping named Ranges, undo, menus, Find, dots | `model.rs`, `pages.rs`, `undo.rs`, `app/pages_glue.rs`, `app/find_overlay.rs`, menus |
| 2 | Shortcuts and the Settings rows | `app/mod.rs`, `settings.rs`, `settings_ui/*` |
| 3 | App triggers | new `src/app/range_apps.rs`, `quick_hide_glue.rs` |

Each phase is usable alone. Phase 1 changes the layout format and gets an independent review.

Tests, all runnable without a desktop:

1. An old layout loads unchanged; broken and duplicate entries do not stop a layout from loading.
2. An empty named Range survives pruning and a restart; an empty unnamed one is still deleted.
3. Deleting Range 2 of 4 keeps every name with its own Corrals and icons.
4. Move a Corral, rename its Range, undo twice: the name goes back first, then the move. Redo restores both.
5. Undoing a removal that had deleted a Range brings back both the number and the right names.
6. A Settings request for a Range that was renumbered meanwhile is refused.
7. Find lists exactly the existing Ranges except the current one, including one that holds only loose icons.
8. Clashing shortcuts are refused; turning Ranges off releases them.
9. App starts and closes: there and back. With a manual switch in between: no return.
10. Two apps in both closing orders; a restart within 3 seconds; a reused process id.
11. A trigger leaves Clear view on. A shortcut follows the setting.
12. A trigger during a drag runs after the drop.

Live checks with sample files: a full-screen game, an elevated app, a Store app, and a shortcut another program owns.

## 7. Maybe later

- **A look per Range.** Needs a way to avoid mixing looks between `layout.json` and `settings.json` after a crash.
- **A private Range** for streaming: Find leaves out the other Ranges, and swipes do nothing until it is left on purpose.

## 8. Decisions

- 2026-12-21: with several trigger apps running, the newest wins. The owner's use is gaming, not streaming.
- 2026-12-21: Range dots are wanted after all, and show the name.

## 9. Phase 3 as built (2026-12-22)

Section 5 holds, with these changes and answers:

- **Closing** is noticed by the 250 ms poll Clear view runs anyway, not by a wait: it looks at the few handles Corral holds and does
  nothing when no listed app runs. An open handle also keeps Windows from reusing the process id, so no creation time is needed.
- **Unknown 1, answered in part:** the right to wait was given for 244 of 250 processes on the owner's PC, 18 of 24 protected or elevated ones
  among them; the other 6 cannot be opened at all. Without the right to wait, the exit code is read. An app that cannot be opened at all
  does not trigger. The owner confirmed one real game; no game with
  kernel anti-cheat was tried.
- **Unknown 2:** the app inside a Store app's frame is looked up, for up to 3 s while it starts. Not tried with a real one.
- **An app with several processes** counts as closed when all of its processes that came to the front have ended.
- **An app belongs to one Range**, at most 64 to a Range. Explorer, the Store frame and Corral itself are refused.
- **Also waits for** an open note editor and Glance.
- **Settings:** `Edit...` > `Show when an app opens...` lists the apps to remove, the ones open now, and `Choose a program...`.
- The logic is in `src/range_apps.rs`, the desktop side in `src/app/range_apps.rs`, process access in `src/app_process.rs`.

## 10. Deleting a Range (2026-12-22, asked for by the owner)

- Settings > Ranges > `Edit...` > `Delete Range...`, also for a Range without a name; not offered for the only Range. The question lists its
  Corrals and says where they go. Enter does not confirm it.
- What is on it moves to the Range before it, or to the next one when it was the first; the Ranges above move down by one. Its name, shortcut and apps
  go. Deleting the shown Range shows the one its things moved to.
- A Corral that would cover another one goes to the nearest free spot, as with Move to Range. An icon that would land on another icon, or that a
  Corral covers only since the move, goes to the nearest free place; one that was covered before stays.
- One undo step. Undo now also puts loose icons back on screen at once; before, they stayed until the next read of the desktop.
- Code: `src/app/range_delete.rs`, `pages::after_delete`, `RangeEdit::Delete`, the question in `src/settings_ui/ranges.rs`.

## 11. Linking from the icon (2026-12-22, asked for by the owner)

- With several icons selected the line reads `Show a Range when one of these opens`; icons that open no program are left out, and nothing is
  marked when they are linked to different Ranges.
- The menu of a program or game icon has `Show a Range when this opens >`: No Range, the Ranges, `New Range...`. The current one is marked. It is offered
  while Ranges are on and the desktop is not locked, also inside a Gate. A Range without a name asks for one first; the name and the link are one undo step.
- **What an icon opens:** a program or a shortcut to one counts by file name, as in section 5. `Update.exe --processStart X.exe` counts as X.
- **Steam and Epic shortcuts name no program.** Corral reads where the game is installed from their own files (Steam: `libraryfolders.vdf` and
  `appmanifest_<id>.acf`; Epic: the `.item` files) and stores that folder, ending in `\`, in the same `apps` list. Every program in it counts as one app,
  so a launcher that starts the game and closes does not end the visit. A game that is not installed gets no menu line; nor do other launchers' links.
- A program's own name goes before a folder. Linking a game from its icon replaces links by name to programs that lie directly in its folder.
- An app still belongs to one Range; choosing another moves it.
- Code: `src/item_app.rs`, `src/app/item_range.rs`, `range_names::{app_folder, range_of_program, link}`.
