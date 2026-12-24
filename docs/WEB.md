# Refdesk on the web, next to the desktop app

What the page cannot do yet, or does differently. To be gone through one by one. Checked in the code of 0.4.2.

**Decide** is a suggestion: *Yes* is worth it, *Later* can wait, *No* does not fit a page.

## The same already

Adding PNG, JPG, GIF, WebP and BMP, moving, resizing, cropping, pen, arrow, rectangle, circle, notes with checkboxes and links, eraser, color picker, undo and redo, zooming, snapping, notes without background, dropping pictures and boards, and the `.refdesk` file itself: either app opens what the other saved.

## Missing

| | On the desktop | On the page | Decide |
| --- | --- | --- | --- |
| ☐ 1 | Paste a picture with Ctrl+V | Nothing happens | **Yes, first.** It is how most pictures arrive |
| ☐ 2 | Select something, change its color, size, opacity | Only for what is drawn next | **Yes** |
| ☐ 3 | Right-click menu and its keys: duplicate, rotate, mirror, flip, group, lock, tidy, front and back | None of it | **Yes** |
| ☐ 4 | Copy a picture or notes to another app | Nothing is copied | **Yes** |
| ☐ 5 | Any color for the pen | Six colors, and what the picker finds | **Yes** |
| ☐ 6 | Export as PNG | Only the `.refdesk` file | **Yes** |
| ☐ 7 | Find, saved views | Missing | **Yes** |
| ☐ 8 | Grid and grayscale have buttons | Only the keys **G** and **Shift+G** | **Yes**, small |
| ☐ 9 | Light, dark and other color sets, larger controls | Dark only, one size | **Yes** |
| ☐ 10 | List of shortcuts | Missing | **Yes**, small |
| ☐ 11 | PDF pages as pictures | Not accepted | **Yes**, without the protection against harmful files that a second process gives |
| ☐ 12 | SVG, TIFF, ZIP | Not accepted | Later |
| ☐ 13 | PureRef boards | Not accepted | Later. Older ones only |
| ☐ 14 | Slideshow | Missing | Later |
| ☐ 15 | Comments on the board | Kept in the file, not shown | Later, shown only |
| ☐ 16 | Notes in every script the computer has fonts for | Latin, Greek, Cyrillic and Arabic. Others are kept, but their letters are not drawn | Later. Fonts would have to be downloaded |
| ☐ 17 | Screen readers | They find nothing | Later. The toolkit does not support it on the web |

## Different on purpose

| | On the desktop | On the page |
| --- | --- | --- |
| 18 | AI assistants | None. An AI on the computer cannot reach into a page, and a page should not open a door for one |
| 19 | Saves the file by itself as you work | Keeps the board in the browser by itself. **Save** downloads a file, as a page may not write to the disk |
| 20 | Any number of boards, each in its window | One board at a time. A second tab waits for the first |
| 21 | Always on top, opening `.refdesk` files with a double click | A page cannot |

## Limits

- A board may hold 1 GB, all of it in memory. Reading and saving a large one stops the page for a moment.
- Undo starts empty after a reload.
- Clearing the browser's data deletes the board that is kept there. **Save** is the only copy that is yours.
- The page cannot know whether a download was cancelled. It takes the board for saved.
- Tested in Chromium only. Not in Firefox, Safari or on a phone, and touch is untested.
- Not hosted anywhere yet.

## How

Points 1 to 10 exist in the desktop's window. Writing them again for the page would give two programs with two sets of bugs. The bars, the menu, the properties and the color sets move to a crate that both use, one at a time, each with the tests it has; then the page gets them for free. That also makes `crates/refdesk/src/ui.rs` smaller, which is the largest and most tangled part.
