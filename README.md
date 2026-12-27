# Corral

**A desktop icon organizer for Windows, built as a personal project with AI coding agents.**

**[Po polsku](README.pl.md)**: Corral speaks English and Polish.

**Status: alpha.** Corral runs daily on one Windows 11 PC, but expect rough edges, most of all in the
newest features; see [Known issues](#known-issues). Download: [v0.8.0-alpha](https://github.com/threppo/corral/releases/tag/v0.8.0-alpha).

![Demo: a messy desktop sorted in one click, drawing a Corral and dragging icons in, Round-up filing a new photo, browsing a Folder Gate, folding, Clear view](assets/screenshots/corral-demo.gif)

56-second demo with sample files, in Corral's preview window ([MP4](assets/screenshots/corral-demo.mp4), [how it was recorded and what was set up](docs/showcase/demo-script.md)).

## Before and after

| | |
| --- | --- |
| ![A messy desktop with icons scattered everywhere](assets/screenshots/desktop-messy.png) | ![The same icons sorted into Programs, Files and Folders Corrals, with a Downloads Gate beside them](assets/screenshots/desktop-sorted.png) |
| Before: icons wherever they landed | After: sorted in one click on first run |
| ![The same Corrals folded down to their title bars, leaving the wallpaper clear](assets/screenshots/desktop-folded.png) | |
| Folded: just the title bars, until you need them | |

Sample files on a plain gradient, the same 41 items in all three.

## Make it yours

![The six Look presets side by side: Adaptive Glass, Frosted Dark, Aurora, Quiet Fade, Clear Minimal and High Legibility](assets/screenshots/looks.png)

Six looks, one click each.

![Demo: Settings beside live Corrals. Changing color, see-through, blur, outline and titlebars, one Corral's own look and Camouflage, then sorting, Details view, resizing, tabs, folding and Clear view](assets/screenshots/corral-settings-demo.gif)

83-second tour of the settings and what a Corral can do, with every change showing live. Recorded before the new looks of v0.8 ([MP4](assets/screenshots/corral-settings-demo.mp4), [how it was recorded](docs/showcase/demo-script.md#the-settings-demo)).

## What's in it

Corral keeps the desktop tidy with a set of building blocks you arrange yourself:

- **Sort on first run**: Corral offers once to put your icons into Programs, Files and Folders
  Corrals and add a Gate for your Downloads folder. Say no and it stays out of the way.
- **Corrals**: movable, resizable containers that hold desktop items.
- **Folder Gates**: a corral that shows a folder and lets you browse it without opening a window, with
  optional read-only **Filter** presets (by file type and/or last 24 hours, 7 days, or 30 days). One Gate can show
  several folders together: right-click its title, then **Folder > Add a folder**.
- **Suggested Corrals**: when many loose icons of one kind pile up, a small card offers to group them. Nothing changes
  before you click.
- **Live search & Find Anything**: press `Ctrl+F` (or choose **Find…**) inside any Corral or Gate to
  filter it live in place. Press `Ctrl+Alt+F` anywhere on Windows — or start typing while Glance is
  open — to search across every Corral, Gate, Range, and loose desktop icon, then press `Enter` to
  open or `Tab` to jump straight to it. Accents are optional: `zolta` finds `Żółta`. Type `>` first to run a command instead, such as starting a
  note, applying a Look preset or opening Settings.
- **Quick Look**: select an item and press `Space` to preview it without opening it. Images, text
  files and folders show their contents, a PDF its first page and a video a frame when Windows has a
  picture of it; other files show their details.
- **Notes**: a Corral for text and checklists. Tick tasks with a click, add one with **+ Add task**,
  and press `Enter` while editing a checklist to start the next. Typing `[]` and a space makes a
  checkbox. Create a note with **New Note Corral** in the desktop menu.
- **Pin to top**: press `Ctrl+P` on an item to keep it first in its Corral or Gate, however the
  rest is sorted.
- **Layout Undo / Redo**: press `Ctrl+Z` / `Ctrl+Y` to undo or redo arrangement changes (moves,
  resizes, folds, tabs, filters, icon placement, and Round-up sorts) without ever touching files on disk.
- **Views**: every Corral and Gate shows its items as Icons, List or Details (sortable, resizable
  columns: Name, Size, Type, Date modified).
- **Sections**: named headings inside a Corral, so one Corral can do the work of several small ones. Drag
  icons between them, or use **Move to section** in their menu. They work in Folder Gates too, and no file moves.
- **Tabs**: stack several Corrals and Gates in one place and switch between them. Flat, Segmented
  and Rounded give each tab its own full-width title bar with its own menu, close and Up buttons;
  Menu only lists the tabs from an arrow on the title. Single Corrals follow the same style, so
  they match. Pick a style in Settings or from a tab set's menu under Tabs > Tab style.
- **Look presets**: change the whole look in one click, from pictures of each one on your own wallpaper. Adaptive Glass bends your wallpaper at its
  polished edges, Frosted Dark is smoky and lit from above, Aurora glows in your wallpaper's colors,
  Quiet Fade melts into the desktop, Clear Minimal is just a fine outline and High Legibility is
  solid. The **Surface** setting picks the material on its own. With Wallpaper Engine, the glass follows the moving picture.
- **Title icons and item counts**: give a Corral a small symbol next to its name, and show how many
  items or tasks each one holds.
- **Camouflage**: icons blend into the wallpaper, for a quieter desktop. **Adaptive glass** tints them
  with the colours behind them; **Quiet fade** keeps their own colours but softer.
- **Round-up**: rules that send new desktop items to the right corral, with a preview before sorting.
- **Saved desk setups**: corral placements remembered per monitor setup and restored when it returns.
  Without them, a Corral moved to fit a smaller screen goes back when the bigger one returns.
- **Start with Windows**: a Settings option that starts Corral as soon as you log in, ahead of other startup apps.
- **Turn Corral off**: from Settings, which hides Corrals and Gates and gives the desktop icons back to Windows.
  Turn it back on from the notification-area icon or Settings; your layout and files are not touched.
- **Clear view**: double-click the desktop to hide corrals and icons, and again to bring them back.
- **Privacy mode**: `Ctrl+Alt+P` turns names, icons and notes into plain bars and shapes while you share
  your screen. Everything stays in place and still opens. Menus and other windows are not covered.
- **Fold**: roll a corral up to just its title bar.
- **Ranges**: separate desktop pages you switch between. Give one a name and a keyboard shortcut to
  jump straight to it. **New Range...** in a Corral's **Move to Range** menu makes one.
  A Range can also show by itself while an app runs: start a game and your Gaming Range is there, close it
  and you are back. Right-click the game's icon to choose its Range; Steam and Epic shortcuts work too.
- **Open all**: open everything in a Corral at once, for example the apps and files you start work with.
- **Glance**: bring all corrals above your windows with a hotkey.
- **English and Polish**: Corral follows the language of Windows, or the one you pick in Settings.
- **Back after a crash**: Corral starts itself again. If it keeps crashing, it stops, gives the icons back to Windows
  and says so.

Sorting, arranging items in corrals and Round-up never move, rename or delete your files; corrals only
reference items on your desktop. Dropping files onto a Folder Gate is an ordinary Windows move
into that folder.

## More screenshots

![Two Corrals and a Folder Gate](assets/screenshots/corrals.png)

| | |
| --- | --- |
| ![The menu of a Folder Gate](assets/screenshots/menu.png) | ![The Documents Corral folded to its title bar](assets/screenshots/fold.png) |
| The menu of a Corral or Gate | A folded Corral |
| ![Settings: Welcome page](assets/screenshots/settings-welcome.png) | ![Settings: Round-up rules](assets/screenshots/settings-round-up.png) |
| Settings: Welcome | Settings: Round-up rules for new icons |

[Settings: Glance shortcuts](assets/screenshots/settings-glance.png). All screenshots use throwaway
sample files.

## My role and AI workflow

I built Corral between 10 and 29 October 2026 with Claude Code and Codex, in a private repository
(about 690 commits). This public repository starts from a single snapshot of that work, so its
history is short on purpose. In December I added Gemini, which wrote most of what is new in v0.3.

**What I did**

- Set the goal and the limits: a native Windows app in Rust that must never lose or move a user's
  files without them asking.
- Made the product decisions the agents brought to me, for example: Corral's own names for every
  feature, the amber accent and the app icon (picked from design options), size snapping off by
  default because resizing felt too snappy, Corrals using the desktop's icon spacing, allowing a
  keyboard hook so Glance shortcuts work everywhere, and the GPL licence.
- Tested by hand in the first week: preview sessions and a two-monitor session in desktop mode
  (switching displays with Win+P, changing resolution), and reported what I saw. One of those
  reports is the [case study](docs/showcase/case-study.md).
- From 13 October on, approved or held every merge into the main branch, after the agents' tests
  and reviews. I read the summaries, test results and review findings; I did not review the
  code line by line, and I did not write the Rust code myself.

**What the agents did**

- **Claude Code** was the lead: it planned the work, split it into written briefs (files it may
  touch, what "done" means, which tests to run), wrote most of the code, ran the test suite, and
  merged branches after my OK. The final live test passes were run by Claude Code itself, with a
  guarded driver script that refuses any click or screenshot outside Corral's own windows and
  works only with scratch files.
- **Codex** took briefs as a worker, each on its own branch in a separate git worktree so parallel
  tasks never edited the same files, and did independent read-only reviews. Any change that can
  move or delete files needed such a review before merging.
- **Gemini** (in Google's Antigravity) wrote most of the v0.3 features in its own worktree: search and
  Find Anything, Gate filters, Undo, Quick Look, Notes, Look presets, pinned items and the new
  Camouflage styles. Claude reviewed that work, and Claude Code ran the tests, fixed some of the
  problems found and merged it after my OK. Gemini fixed the rest.
- Every live test session was written up: what passed, what failed, which branch fixed it and
  what was still open. The [verification record](docs/showcase/verification.md) separates what was
  checked fresh on this code from older results, and what I tested from what the agents tested.

Also here: [how the demo was scripted and recorded](docs/showcase/demo-script.md), using only sample files.

## Requirements

- Windows 11, 64-bit (x64). The code also targets Windows 10, but that has not been tested.

## Building

You need a Rust toolchain targeting `x86_64-pc-windows-gnu`.

```powershell
cargo build --release
```

The executable is written to `target\release\corral.exe`. `cargo test` runs the unit and
integration tests.

Optionally, `scripts\build.ps1` wraps `cargo` (`-Release`, `-Test`, `-Check`). It uses a
portable Rust toolchain if one is found at the path given by the `CORRAL_PORTABLE_RUST`
environment variable, and otherwise uses `cargo` from your `PATH`.

## Running

Download `corral.exe` from the [v0.8.0-alpha release](https://github.com/threppo/corral/releases/tag/v0.8.0-alpha)
and run it. There is no setup program.

1. It opens in a preview window showing your own desktop items, and your real desktop stays as it
   is. The first time, it asks whether to sort them.
2. When you like what you see, click **Use on my desktop** at the top of the preview. Your
   arrangement comes with you.
3. To keep it, turn on **Start with Windows** in Settings. You can turn Corral off there too, which
   gives the desktop icons back to Windows.

From a command line, `corral.exe --desktop` goes straight to the real desktop.

**Without questions:** `corral.exe --install` installs, and `corral.exe --uninstall --quiet` removes it again and keeps
your Corrals and settings.

**Portable:** unpack `corral-portable.zip` from the same page, or put an empty folder named `corral-data` beside `corral.exe`. Settings, layout, backups and logs then stay
in that folder, and nothing is installed. A layout names files by their full path, so Corrals holding files from one
PC's desktop don't follow you to another.

Settings > About has the rest:

- **Check for updates** looks at this page's releases and installs a newer one after asking. Corral goes online
  only when you click it. The download is compared with the checksum GitHub lists, and if the new version
  doesn't start, Corral goes back to the old one.
- **Report a problem** shows you a few facts about your Corral, without file names. Post them as a new issue on GitHub, or
  copy the text into a message.
- **Remove Corral** gives the desktop icons back to Windows and removes the program. It is also in Windows'
  Settings > Apps. Your files stay where they are, and you choose whether your Corrals and settings are kept.

## Known issues

- New in v0.8 and tried with a real mouse and keyboard on one PC with one monitor: the new looks, the glass that follows
  Wallpaper Engine, Polish, and starting again after a crash. Other live wallpaper programs were not tried. A portable Corral
  ran on a real desktop; `--install` and `--uninstall --quiet` were only tried with sample folders.
- Add-ons that other programs put in the right-click menu run inside Corral. One that crashes takes Corral down with it;
  Corral then starts again. One that hangs makes Corral wait.
- New in v0.7: **Check for updates**, **Report a problem** and **Remove Corral**. Updating has been done once on a real
  desktop; removing Corral and going back after a failed update were only tried with sample folders.
- New in v0.6 and tried on sample files, mostly without a real mouse and keyboard: **Sections**, **Privacy
  mode**, Ranges that follow an app, **Open all**, and deleting a Range. Ranges that follow an app work with
  a real game, but were not tried with Store apps or games that have anti-cheat.
- New in v0.5 and tried on sample files, mostly without a real mouse and keyboard: arrow keys in icon view,
  checkboxes while editing a Note, Look presets as pictures, **New Range...** in the menu, a free spot for a
  Corral moved to another Range, and the shorter menu.
- The features added in v0.3 and v0.4 were tried with real mouse and keyboard input on sample files for
  v0.4.1. Not covered: the notification-area menu, the Range shortcut keys, a second monitor with these features, and 250 % display scaling.
- The arrow keys move the selection inside a Corral or Gate, but not between loose icons on the desktop.
- The glass takes a new look at a live wallpaper every few seconds, so fast movement shows in steps.
- A look saved before v0.4 stays as it was. Apply the Look preset again to get the new version.
- **Revert last preset** is remembered separately by the Settings window and by the desktop menus, so
  revert a Look preset from the same place you applied it.
- Versions before v0.3 can't read a layout that contains a Note, and versions before v0.4 drop the names
  and shortcuts of Ranges. Versions before v0.6 drop the sections of Folder Gates. Keep a copy of the `Corral` settings
  folder if you might go back.
- The release `corral.exe` is not code-signed, so Windows SmartScreen may warn before the first run.
- UI Automation currently covers the Settings window; desktop Corrals and Gates are not yet exposed to screen readers.

## Settings and layouts

Settings and corral layouts are stored in a `Corral` folder under `%APPDATA%`, or in `corral-data` for a portable Corral
(`settings.json`, `layout.json`, backups). The About page in the settings window shows the
exact locations in use.

## Licence

Corral is free software under the GNU General Public License, version 3 or (at your
option) any later version. See [LICENSE](LICENSE). Licences of the third-party components
it uses are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
