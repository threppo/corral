# Privacy mode

Asked for by the owner on 2026-12-22. Corral's own design: another desktop organizer has a mode for the same purpose, of which only a
short description was read.

## 1. What it is for

Sharing the screen, or working where others can look. The desktop keeps its places and works as before, and shows nothing about what is on it.

## 2. What is hidden

- Names of files and folders, titles of Corrals, Gates and tabs, details columns (their headings stay), the path in a Gate's error, note text,
  the name of a Range in the pill after a switch: each is a plain bar. The bar has one of four lengths, picked from the name but not showing how long it is.
- Icons and thumbnails: one plain shape for a file, one for a folder. The picture under a dragged item is the same.
- Check boxes stay, with their state. Item counts next to titles go.

What needs the text itself is refused, with a word why: Quick Look, editing a note that has text, ticking a task. Find anything lists commands only.
Turning the mode on closes an open preview, Find, and any open name or note editor; what was typed is kept.

## 3. What it does not hide

- What the user opens on purpose: right-click menus, dialogs, the box for renaming, the text typed into a search, Settings and its pictures.
- Other programs, File Explorer included, and the desktop when Corral is off, closed or has crashed.
- Shapes tell files from folders, and places stay the same. It is a cover, not protection: no file is locked or moved.

## 4. Switch

- `Ctrl + Alt + P`, in the menu of the desktop and of the taskbar icon, in Find anything, and in Settings > Clear view > Privacy mode. The shortcut can be
  `Ctrl + Alt + H`, `Ctrl + Alt + Shift + P` or off. The menus name it only while Windows gives it to Corral; otherwise another program has it.
- A pill says whether it is on, and which keys turn it off.
- It stays on over a restart, and restoring a backup does not change it.

## 5. Code

`src/privacy.rs` (masked text, plain icon), `src/app/privacy_glue.rs` (switch, refusals). A masked text is a run of one reserved character that
`render.rs` measures and draws as a bar, so a new place that shows a name needs `App::private_text` and nothing else.
