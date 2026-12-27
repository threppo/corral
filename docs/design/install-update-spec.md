# Update, remove, report: spec

2026-12-22. What someone who downloads Corral needs besides the program itself. Everything is on **Settings > About**.

## 1. Rules

- **Corral goes online only when the user clicks.** No check in the background, no telemetry, nothing about the user in a request.
- **Nothing is deleted that Corral did not make.** Fixed file names only, never a folder with its contents.
- Every step that fails leaves a Corral that works, and says what happened.

## 2. Check for updates (`src/update.rs`)

1. **Check for updates** asks GitHub for the releases of `threppo/corral`. The highest version number wins; pre-releases count, because every release so far
   is one. A release counts only with a `corral.exe`, a download address in this repository and a SHA-256.
2. "v0.7.0 is available" and **Update…**, which asks first and offers **What's new** (the release page).
3. Download to `corral-update.exe` beside the program, check size and SHA-256, read it back.
4. Close Corral the same way its Exit command does; wait for its watchdog too, which would otherwise show the desktop icons again under the new one.
5. Copy `layout.json` and `settings.json` to `before-update` in the settings folder.
6. `corral.exe` becomes `corral-previous.exe`, the download becomes `corral.exe`, and Corral starts the way it ran before.
7. **It must have its window within 15 s and still run 3 s later.** If not: stop it, put the old program and the copied files back, start the old one, say so.
8. Settings opens again on About, from the new program. Until then its window does not close.

The SHA-256 comes from the same place as the file. It catches a broken or changed download, not somebody who took over the GitHub account. Only
signing would help there.

A program inside a `target` folder is a developer's build: it shows the release page instead of replacing itself.

## 3. Remove Corral (`src/removal.rs`)

- Two ways in: **Remove…** on About, and **Corral** in Windows' Settings > Apps, which starts `corral.exe --uninstall`.
- The Apps entry is written by Corral itself when it starts on the desktop from `%LOCALAPPDATA%\Programs\Corral`, so older installs get one too and the
  version there is always right. Current user only, no administrator rights.
- It asks once, with a checkbox **Keep my Corrals and settings** (on). Off sends the `Corral` settings folder to the Recycle Bin.
- Order: close Corral (which shows the desktop icons again), Start with Windows, Apps entry, settings if asked, logs, program files.
- Start with Windows is removed only when its task runs this very program.
- Program files are `corral.exe`, `corral-previous.exe` and `corral-update.exe`; the folder goes only when it is empty then.
- A running program cannot delete itself, so `corral.exe` moves to the Temp folder, which Windows cleans up.
- A `corral.exe` outside the install folder stays; the last message says it can be deleted.

## 4. Report a problem (`src/report.rs`)

- Shows the text first, then opens a new GitHub issue in the browser with it filled in. Posting is the user's click there. **Copy text** puts it on the
  clipboard instead, for people without a GitHub account.
- The text: Corral's version, Windows' version, size and scale of each display, how many Corrals, Gates and Notes, and where the last crash was.
- **The log itself is never included**: it holds file names. A crash gives its place in the source and the message only when it is one of Rust's own
  standard sentences, which cannot contain a name.

## 5. Portable (`src/home.rs`)

- **A folder named `corral-data` beside `corral.exe` makes it portable.** Settings, layout, backups and logs are then in that folder and nowhere else. The
  name is not just `data`, which a Downloads folder could already have. Decided once, at the start.
- "Use on my desktop" starts Corral from where it is: no copy, no Start menu shortcut, no entry in Windows' Apps.
- Updates replace the program in its folder. `corral-data` stays.
- Start with Windows works, because the user asks for it. It is the one thing Corral leaves outside the folder, and Remove Corral takes it away.
- Remove Corral does not offer the Recycle Bin: a USB drive may not have one. It says where the two things to delete are.
- It can run beside an installed Corral, but only one of them can be on the desktop.
- **Limit:** a layout names files by their full path, so Corrals with files from one PC's desktop do not follow to another PC.

## 6. Without questions, for winget (`src/install.rs`)

- `corral.exe --install` copies the program to `%LOCALAPPDATA%\Programs\Corral`, writes the Apps entry and a Start menu shortcut. An installed Corral
  that differs is replaced as in section 2, from step 4 on, with the same way back. The download itself stays.
- `corral.exe --uninstall --quiet` removes as in section 3, without a question, and **always keeps Corrals and settings**.
- Both end with 0, or with 1 and the reason on stderr.
- The Start menu shortcut is made at the first install only, so a user who deletes it is not overruled by updates. A shortcut of that name that starts
  something else is left alone, also when Corral is removed.
- `scripts/package.ps1` makes the portable zip and the winget manifests from a finished program. The manifests forbid administrator rights: Corral would be
  restarted with them and could not take drops from File Explorer.

## 7. Back after a crash (`src/watchdog.rs`)

- The watchdog that already gave the icons back when Corral died now also starts it again, but only after a crash: a Rust panic, or the code Windows gives a
  program that broke. Not after closing Corral, ending it in Task Manager or signing out.
- At most 3 times in a row. A run of 10 minutes counts as a good one and starts the count again. After the third, the icons stay with Windows and a message
  offers **Report a problem**.
- Starts made by an install or update are left alone for the first 20 seconds: those have their own way back.

## 8. Not in this step

Signing, a check in the background.
