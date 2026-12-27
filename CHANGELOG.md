# Changes since v0.2.0

Newest first. Every version is an alpha; downloads and full notes are on the
[releases page](https://github.com/threppo/corral/releases).

**In short:** since v0.2.0 Corral got search, previews, notes, undo, redesigned looks, named Ranges that can follow a game,
sections, a privacy mode, its own updates and removal, and Polish.

## Not released yet

New:

- **Gates that gather:** a Folder Gate can show up to 12 folders together. Right-click its title, then **Folder > Add a folder**.
  New files go to the first folder, and no file moves between them by itself.
- **Suggested Corrals:** when 6 or more loose screenshots, pictures, documents, music and video files or archives pile up on the
  desktop, a small card offers to group them. Nothing changes before you click. Turn it off in **Settings > Round-up**.

## v0.8.0-alpha (2026-12-25)

New:

- **Better-looking Corrals:** one calm pane with a soft shadow, rounded selection, smoother animations and text that stays
  readable on any wallpaper. All six Look presets are redrawn.
- **Glass that moves:** with Wallpaper Engine, Adaptive Glass follows the moving wallpaper. It only looks while it shows.
- **Polish:** Corral follows the language of Windows. Change it in **Settings > Welcome > Language**. There is a
  [Polish guide](README.pl.md) too.
- **Settings that show:** small moving pictures and choices as pictures instead of long texts, and crisp color circles.
- **Back after a crash:** Corral starts itself again within a second or two. If it keeps crashing, it stops and gives the icons
  back to Windows.
- **Copy text** in **Report a problem**, for people without a GitHub account.
- **Portable:** with a folder named `corral-data` beside `corral.exe`, Corral keeps everything in that folder and installs
  nothing.
- **Install without questions:** `corral.exe --install` installs or updates Corral and adds it to the Start menu.
  `corral.exe --uninstall --quiet` removes it and keeps your Corrals and settings.

Better:

- `Ctrl+A` selects the Corral or Gate you are in, not everything on the desktop. A second `Ctrl+A` takes the rest of the
  desktop, but never files inside a Gate.
- A new note finds a free spot instead of covering another Corral.
- Turning off **Start with Windows** in one copy of Corral no longer turns it off for another.

## v0.7.0-alpha (2026-12-22)

All in **Settings > About**:

- **Check for updates** installs a newer version after asking, and goes back to the old one if the new one doesn't start.
  Corral goes online only when you click it.
- **Report a problem** opens a new issue in your browser with a few facts filled in. You see the text first.
- **Remove Corral** gives the desktop icons back to Windows and removes the program. Your files stay where they are.

## v0.6.0-alpha (2026-12-22)

New:

- **Sections:** named headings inside a Corral or Folder Gate.
- **Privacy mode** (`Ctrl+Alt+P`): names, icons and notes become plain bars and shapes while you share your screen.
- **Ranges that follow an app:** start a game and its Range shows; close it and you are back.
- **Open all** opens everything in a Corral at once, after asking.
- **Delete Range** in **Settings > Ranges > Edit...**.

Better:

- Undo puts loose icons back right away.
- Dropping a big selection on a Folder Gate no longer asks Windows to move files that are already there.

## v0.5.0-alpha (2026-12-22)

New:

- **Arrow keys** move the selection in icon view.
- **Look presets as pictures** on your own wallpaper.
- **New Range...** in the **Move to Range** menu, and an **Add...** button in Settings.
- **Real checkboxes** while you edit a note.

Better:

- One shorter menu for Corrals, Gates and notes, always in the same order.
- A Corral moved to another Range finds a free spot when its place there is taken.
- An empty Corral says "Drop files here".

## v0.4.1-alpha (2026-12-22)

Better:

- The first unfold of a Gate no longer freezes halfway, and folding large Corrals stutters less.
- Search finds names with accents when you type without them: `zolta` finds `Żółta`.
- **Find Anything** scrolls through all matches and shows icons for files in Gates.
- **Quick Look** shows PDFs, videos and other files that have a thumbnail in File Explorer.
- The pin mark is easier to see.

Fixed:

- `Esc` in a note keeps what you typed.
- `Ctrl+Z` could reach another window after you moved a Corral to another Range or edited a note or a name.
- "&" was missing from names in the filter menu.
- A search in a filtered Gate now counts everything in the Gate.

## v0.4.0-alpha (2026-12-21)

New:

- **Look presets, redesigned**, each with its own material: Adaptive Glass, Frosted Dark, Aurora (new), Quiet Fade, Clear
  Minimal and High Legibility. The **Surface** setting picks the material on its own.
- **Named Ranges** with keyboard shortcuts, a **Move to Range** menu, and a row of dots that shows which Range you are on.

Changed:

- Clear Minimal and High Legibility had their opacity the wrong way round.
- Dark icon labels have a light halo instead of a black shadow.
- **New Note Corral** is no longer in the notification-area menu.

## v0.3.0-alpha (2026-12-15)

New:

- **Find Anything** (`Ctrl+Alt+F`) searches every Corral, Gate and desktop icon, and runs commands. `Ctrl+F` filters one
  Corral or Gate.
- **Quick Look** (`Space`) previews images, text files and folders.
- **Notes** with text and checklists.
- **Undo and redo** (`Ctrl+Z`, `Ctrl+Y`) for changes to your arrangement. Files are never touched.
- **Pin to top** (`Ctrl+P`).
- **Gate filters** by file type or by how recent a file is.
- The first **Look presets**, title icons and item counts.
- Two new Camouflage styles, Adaptive glass and Quiet fade, instead of the old two-tone look.

Fixed:

- Selecting an item no longer highlights it in a second Gate on the same folder.
- The bar at the top of the preview matches the dark window.
- Corrals sorted in the preview no longer start out too small on a large screen.

## v0.2.1-alpha (2026-11-05)

Fixed:

- Running `corral.exe` again while Corral is on your desktop opens Settings instead of a second copy that could overwrite
  your layout.
- Running it again while a preview is open brings that preview forward.

## Going back to an older version

Copy your `%APPDATA%\Corral` folder first:

- Versions before v0.6 drop the sections of Folder Gates.
- Versions before v0.4 drop the names and shortcuts of Ranges.
- Versions before v0.3 can't read a layout that contains a Note.
