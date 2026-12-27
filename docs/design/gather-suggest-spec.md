# Gates that gather folders, and suggested Corrals: spec

Status: built for the version after v0.8.0 (2026-12-25).

## 1. Gathering

- A Folder Gate can show up to 12 folders together. The first one is its **main folder**. Stored as `more_folders` beside the main folder's path.
- **Folder > Folders shown here** lists them with a check mark. Unchecking one stops showing it; unchecking the main folder makes the next one the main folder.
  The last one cannot be unchecked. **Add a folder...** opens the folder picker. Both can be undone with `Ctrl+Z`.
- Everything a Gate has works on the whole: sorting, filters, search, sections, pins, Quick Look, Open all.
- **New files go to the main folder:** drops, Paste and New. **Open folder** opens it.
- **No file ever moves between gathered folders by itself.** Files dragged out of the Gate and dropped on it again stay where they are, unless `Ctrl`, `Shift`,
  `Alt` or the right button says otherwise.
- Files from several folders can be selected, dragged and right-clicked together. For one file, the menu has **Show in folder**.
- A subfolder opens inside the Gate, whichever folder it is in. Up leads back to the gathered view.
- A folder that is missing or offline is left out and marked in the menu; the others show. The main folder still explains itself when it is missing.
- A slow folder does not hold up the rest: what is there after 1.5 seconds shows, and the slow ones follow. Their earlier files stay on screen meanwhile.
  A folder that hangs is waited for once, not again with every refresh.
- The desktop itself cannot be added: its icons are on the desktop already.

## 2. Suggested Corrals

- When 6 or more loose icons of one kind lie on the desktop, a small card appears beside them: what they are, how many, a few of their icons, **Group them** and
  **Not now**. Kinds: screenshots, pictures, documents, audio and video, archives. Never programs, shortcuts and folders: people keep those loose on purpose.
- **Nothing changes before the click.** Pointing at the card lights up the icons it means.
- **Group them** makes a Corral at a free spot near the icons and puts them in it. When a Corral already holds mostly that kind, the card offers that one.
  Only the arrangement changes, never a file, and `Ctrl+Z` takes it back.
- **Not now** keeps that kind quiet until there are twice as many.
- One card at a time. It is part of the desktop: never above a window, not on a locked desktop, in Clear view or before the first-start question is
  answered. Not while Round-up has rules to follow.
- During a drag the card stays as it is; it is worked out again after the drop.
- **Settings > Round-up > Suggest Corrals** turns it off.
