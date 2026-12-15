# Verification record

What has been checked, when, by whom and on which code. Corral was developed privately from
10 to 29 October 2026; the public repository starts with a single snapshot commit (`72d75fc`), so
older results refer to private commits that are not published. A result is only listed against
code it was actually run on.

Environment for everything below: Windows 11 Pro, x64, Rust 1.99.0 (`x86_64-pc-windows-gnu`).
Monitors for the live tests: 2560×1440 at 100 % and 3840×2160 at 250 %.

## Fresh checks on the public code (29 October 2026)

Run by Claude Code in this repository, at the commit named.

| Check | Code | Result |
| --- | --- | --- |
| `cargo test --offline` on a clean copy of the repository | `72d75fc` | 1247 unit tests passed, 3 ignored; 14 integration tests passed (`tests/`) |
| Same, on this documentation branch | see the commit that adds this file | 1247 + 14 passed, 3 ignored (re-run after the documentation changes; no code changed) |
| Release build of `corral.exe` (v0.1.0-alpha) | `72d75fc` | builds; local folder paths rewritten at build time; a byte scan of the exe found no user name, home-folder path or private project name |
| The release exe started in preview mode on scratch files for 4 seconds | `72d75fc` | started, ran and exited with code 0 |
| Release asset downloaded back from GitHub | v0.1.0-alpha | SHA-256 identical to the local build |
| Text scan of every published file for personal paths, names and internal-only markers | `72d75fc` | 0 hits (the scan script lives in the private repository) |

## First-run sort and preview button (5 November 2026)

Run by Claude Code on the code of v0.2.0-alpha, with a debug build unless noted.

| Check | Result |
| --- | --- |
| `cargo test --offline` | 1431 unit tests passed, 4 ignored; 14 integration tests passed |
| First-run dialog on sample files, guarded driver: Sort, Not now, no second question after a restart | as designed; 41 of 41 items accounted for |
| "Use on my desktop" with Corral already running on the desktop | a notice; nothing started |
| The whole new-user path on the real desktop, into a throwaway layout, with the owner's OK | 31 of 31 items sorted, the preview closed, Corral started on the desktop, the same files and names afterwards |
| Independent reviews of both changes | two rounds; the defects found were fixed before merging |

| v0.2.1-alpha: a start with no arguments beside a running desktop Corral | Settings opened, no preview, nothing written; a preview on its own layout still opened |

The lead agent read windows and files for these results. It took no pictures of the real desktop.
Not tested: several monitors on this path, and a machine other than the development PC.

## Screenshots

`desktop-messy.png`, `desktop-sorted.png`, `desktop-folded.png`: taken by Claude Code on
5 November 2026 from a v0.2.0-alpha debug build, using 41 throwaway sample items and the positions
a real first-run sort gives in the preview. Items were placed from a prepared layout, not by the
dialog, so the Downloads Gate could show a sample folder.

All other screenshots were taken by Claude Code on 29 October 2026 with a guarded test driver that
refuses to click or capture anything that is not a Corral window. They use throwaway sample files
and a scratch settings file, not real desktop items or settings.

- `corrals.png`, `menu.png`, `fold.png`: preview window, built from the private code a few hours
  before the public snapshot. The changes between that build and `72d75fc` were internal renames,
  removal of a layout importer and a new About-page notice; none of them is visible in these three
  images.
- `settings-welcome.png`, `settings-glance.png`, `settings-round-up.png`: Settings window, built
  from the same source as `72d75fc`. The Personalization page was left out because its preview
  shows the real wallpaper.

## Settings demo recording (5 November 2026)

Run by Claude Code as a release build, in preview mode with sample files. [How it was
recorded](demo-script.md#the-settings-demo), including what was set up in advance.

| Check | Result |
| --- | --- |
| `cargo test --offline` on the branch | 1433 unit tests passed, 4 ignored; 14 integration tests passed |
| Three complete recorded takes in a row | Same final layout (compared case-sensitively), no problems in Corral's log |
| Final frames of those takes | SSIM 0.95 and 0.96. A difference image shows only the blurred backdrop inside the Corrals, which depends on where the preview window happened to open. The Settings side had no differences |
| Recording review | One frame per second across the chosen take: only Corral, sample files and the wallpaper |
| Guard: a sample file opened from a Corral on purpose | The run stops at the next step once the viewer holds the foreground |

Rehearsals found one real bug, fixed in this change. After a slider or color change, Settings gave
the app only 200 ms to confirm it. An app busy rebuilding the blur missed that, so Settings saved
through its settings file, which worked, and showed "Engine confirmation unavailable. Appearance
change queued in settings." A final change now waits up to 1.5 seconds, on a background thread, and
that notice now reads "Saved. Corral will show this as soon as it can." The new wording itself was
not seen live, because the notice no longer appeared in the rehearsals.

## Demo recording (5 November 2026)

Run by Claude Code on v0.2.1 plus two test-only hooks, as a release build, in preview mode with
sample files. [How it was recorded](demo-script.md), including what was set up in advance.

| Check | Result |
| --- | --- |
| `cargo test --offline` on the branch | 1433 unit tests passed, 4 ignored; 14 integration tests passed |
| Three complete recorded takes in a row | Same final layout (compared case-sensitively), final frames SSIM 1.000, no problems in Corral's log |
| Recording review | One frame per second across the whole of the chosen take: only Corral and sample files |
| Sample preview with no sample Downloads folder set, then one outside the scratch folder | No Gate is created in either case, and the real Downloads folder is not used |
| Guard: a sample file opened from Corral on purpose, so its viewer takes the foreground | The run stops at the next step |

The takes caught three mistakes in the demo setup before this result. A press too soon after a
click opened a sample file in the image viewer. One take typed "pHOTOS", so the script now sends
characters rather than key presses; the cause was not established, though the inverted case points
to Caps Lock. Some takes left the new image unfiled, because the sample layout lacked a flag
that every new layout has, and the one-time pass for layouts from before Round-up counted the image
as already seen. With the flag set, the Round-up scene worked in 12 of 12 repeat runs. A real first
start uses a new layout, so this does not apply to it. It could apply when a layout from before
Round-up first loads, as designed.

## Demo recording (29 October 2026)

This earlier recording has been replaced by the one above.

Driven by Claude Code with the same guarded driver, on the v0.1.0-alpha `corral.exe` (`72d75fc`),
in preview mode with sample files and blur off. Every step was rehearsed first and checked with
screenshots, then recorded: drawing and naming a Corral, dragging four files in, resizing, opening
a folder inside a Folder Gate and going back up, folding and unfolding, and three Settings pages.
All of them behaved as expected, with one exception: the rehearsal showed that clicking a Corral's
title does not start a rename, although the Settings Welcome page says it does. Renaming works
through the Corral menu. The recording itself used the release as it was; afterwards the Welcome
text was corrected to point to **Rename Corral** (the release download still has the old text,
noted under Known issues).

## Historical: live tests driven by the lead agent (private history)

**29 October 2026, Folder Gates pass.** Claude Code drove a running Corral with the guarded
driver, in the preview and in desktop mode on both monitors. Passed: Gate keyboard navigation,
switching tabs and folding with a Gate tab, sorting a Gate (stored per folder), hiding shortcut
arrows, copy and paste inside a Gate, drops onto a Gate from a Corral and from Explorer, creating a
Gate by Alt-dropping a folder, a 5000-file folder opening and scrolling, Gate menus while a large
folder loads, a Gate moved to the 250 % monitor without a message flood, Glance and Clear view with
a Gate. Three failures were found and fixed on branches, each re-checked live on its branch build
before merging: no rubber-band selection in Gates, double-click on empty Gate space did nothing,
and the empty-space menu was the folder's full Shell menu instead of Corral's. What stayed open is
listed under Known issues in the README.

That pass ran on private code from before the public snapshot. Since then, settings keys and names
were renamed, two interop features became settings-driven and a layout importer was removed. The
unit tests were re-run on the new code (above); the live pass was **not** repeated.

## Historical: my own hands-on tests (private history)

These are tests I ran myself, by hand, on much older code (two to three weeks before the public
snapshot). The results were recorded at the time as "user-reported" because I described what I saw
and the agents logged it.

- **13 October, preview.** Resizing: outer margin, cursors, raise on press and losing the mouse
  mid-resize all passed. I reported that resizing a Folder Gate felt laggier than a Corral, that
  Gates had no scrollbar yet, and that the size tooltip showed on every resize. Moving between
  Ranges, showing a Corral on all Ranges and Camouflage colours worked. I found the drop bug in the
  [case study](case-study.md) and re-tested its fix the same day; I also reported that moving
  Corrals was slightly choppy, with the wallpaper trailing by a few frames.
- **14 October, desktop mode, both monitors.** Saved desk setups: switching between one screen
  and two screens with Win+P (twice, moving Corrals in between) and changing the main monitor from
  2560×1440 to 1920×1080 and back. Every setup came back with its own positions. The final "stop"
  step failed because the test script also ended Corral's watchdog, which left the desktop icons
  hidden; the script was fixed.
- **14 October, desktop mode.** First Glance experiments. Several variants behaved the same; I
  asked the lead agent to choose one, and it picked the one that changed the least.
- **16 October.** Docking a Corral's title at the top of the screen: passed.

## Not covered

- Every result above was produced on one Windows 11 machine. Since 15 December 2026 GitHub Actions also
  builds each push and runs the tests, except those for drag and drop, Windows shell menus and the desktop view.
- Windows 10 has not been tested, although the code targets it.
- Touch and pen input have never been tested.
- The UI tests rely on test tooling kept in the private repository; the public repository contains
  the unit and integration tests only.
- The release exe is not code-signed.
