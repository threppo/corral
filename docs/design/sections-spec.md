# Sections

Asked for by the owner on 2026-12-22, from `next-steps-2026-12.md`: a heading line inside a Corral, so that one Corral can do the work of several small ones. Folder Gates got them the same day.

## 1. What a section is

- A Corral of icons can have up to 12 sections, and so can each folder a Folder Gate shows (section 5). A note has none.
- A section is a name and the icons that belong to it. Icons without a section stand above the first heading.
- Sorting and "Pin to top" work inside each section. A Corral without sections looks, works and is stored as before.
- An icon that leaves the Corral leaves its section. A file renamed in Corral keeps it.

## 2. What the user does

- **New section** is in the menu of the titlebar, of an empty place in the Corral, and of a heading. It adds the heading at the end and opens its name for typing.
- **Move to section** in the menu of icons moves the selected ones, also into a new section.
- Dragging works everywhere: into a place between icons, or onto a heading for the front of that section. While dragging, a line under the heading shows which
  section takes the icons; a list shows the exact place instead. In a sorted Corral an icon can be dragged to another section without turning the sorting off.
- A double-click on a heading renames it. An empty name leaves only the line.
- A right-click on a heading: rename, move up or down, new section, **Remove heading, keep icons**. The icons join the section before it. No file is touched.
- Ctrl+Z takes back each of these.
- Arrow keys walk from section to section. A search shows only the headings that have matches. Privacy mode hides the names of headings.
- With the desktop locked, sections cannot be changed.

## 3. Drawing

The heading is as high as a list row (24), or 28 above icons: the name in the text colour of icon names, semibold, then a thin line to the right edge. A name
that does not fit ends in dots. The headings scroll with the icons. When a section is brought into view its heading comes along.

## 4. Not included

Folding a single section, dragging a heading, an own colour for a section, "Open all" for one section, Round-up rules that aim at a section. New files that Windows
or a Round-up rule puts into the Corral start above the first heading; files dropped from another window go where they are dropped.

## 5. Folder Gates

- Sections are only a way of showing the folder. No file or folder is made, moved or renamed for them, and File Explorer shows nothing of them.
- They belong to the folder, not to the Gate: a subfolder opened in the Gate has its own or none, and two Gates that show the same folder show the same sections.
- The menus, naming, search, keys and undo are the ones of a Corral. The Gate's sorting decides the order inside a section.
- Dragging a file to another place of its own Gate moves it to the section there and nothing else. On a folder or a program in the Gate it is still a drop onto
  that, and with Ctrl, Shift, Alt or the right button Windows decides as before.
- A file dropped on a section from elsewhere is moved or copied into the folder as before and stands in that section. New files stand above the first heading.
- A file renamed in Corral keeps its section. Renamed or replaced under another name by something else, it is a new file and starts at the top; the same goes
  for all sections of a folder that is renamed or moved.
- While a folder is loading or cannot be opened the Gate shows no headings, and nothing about them is changed.

## 6. Code

- `src/sections.rs`: the data on a Corral (`sections` in the layout file, left out when empty) and `place`, the one way icons are put into a section.
- The layout file has `folder_sections`, by folder, for Folder Gates (left out when empty). Files that went away are dropped from it at the next change of
  the sections, never only because the folder was read.
- `src/app/metrics.rs`: `Heads` in the grid. Drawing, clicks, drops, keys and scrolling read the same grid, so they agree on where a heading is.
- `src/app/section_glue.rs`: menus, naming, drawing, drops.
