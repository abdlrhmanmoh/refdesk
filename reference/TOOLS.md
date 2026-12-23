# Porting the GTK tools

The checklist, order and design for the drawing and editing tools. Tick things off here as they land and are tried by
hand. Deleted with this folder when the port is done.

**Read-only plan, native state at `89c6029`.** GTK line numbers refer to `git show main:…` (`reference/gtk-src` differs from main).

Refs: **I** `src/ui/input.rs`, **W** `ui/workspace.rs`, **C** `ui/controls.rs`, **N** `ui/notes.rs`, **D** `ui/dialogs.rs`, **R** `src/render.rs`, **U** `src/ui.rs`, **Nav** `ui/navigation.rs`, **V** `ui/navigator.rs`.

Corrections to the guess:
- GTK has **no rotate handle** and **no item copy/paste** (only image paste and Ctrl+D).
- Plain drag on empty board **box-selects** in GTK and pans natively.
- The eframe `clipboard` feature is off, so Ctrl+V cannot paste an image yet.

## 1. Checklist
✔ done, ◐ partial, ✘ none.

**View and navigation**

| GTK feature | Ref | Native / reuse | Missing | Size |
|---|---|---|---|---|
| Pan: Space-drag, H, middle/right drag; grab cursor | I194,247; W416 | ◐ empty, middle, right | Space, H, cursor | S |
| Wheel 1.16/notch eased 110 ms; touchpad continuous; 0.001–32 | I285-335; W325 | ◐ zooms | easing, limits | S |
| `+ -`, `1`, F, Shift+F, zoom buttons and % | I129,138-146; C637 | ◐ F, Fit, %; `focus_selection` | rest | S |
| Double-click image: frame, again returns | W506-513; Nav55 | ◐ `focus` | return point | S |
| PageUp/Down images, Alt+Left return | I60-73; Nav103 | ✘ | all | S |
| Tab hides controls; Esc restores | I43,113; C737 | ✘ | all | S |
| Grid G (dots, not exported) | R394 | ✘; `Frame.grid` | wiring | S |
| Grayscale Shift+G | I125 | ✘; `Frame.gray` | wiring | S |

**Selection and arranging**

| GTK feature | Ref | Native / reuse | Missing | Size |
|---|---|---|---|---|
| V; click, Shift-click; click inside a multi-selection narrows | W481-531 | ✔ | V | S |
| Box select (Shift adds; frames only by outline) | W488-495,584 | ✘; `Item::touches` | all | M |
| Ctrl+A | W279 | ✘; `select_all` | key | S |
| Move; all-or-nothing limits | W601-667 | ✔ `move_selected` | — | — |
| Snap to edges/centres, 5 px, after 3 px; Ctrl disables, even when stationary; guides | `ui/snap.rs`; I10-25; R341 | ✘; `snap::align` uses **6 px**, lacks GTK's on-screen guide check | wiring | M |
| Outlines, group box | R447 | ◐ item outlines | group box | S |
| Corner resize, proportional, top-left fixed; cursors | W351-381,629 | ✘; `transform`, `scale_about` | all; four corners, see 5 | M |
| Note width/height handles reflow | W614; R468 | ✘; engine `Reflow` | all | M |
| Delete/Backspace | I147 | ✔ | — | — |
| Ctrl+D, offset 24 px | W283 | ✘; `duplicate` | key | S |
| `[` `]` | W289 | ✘; `reorder` | keys | S |
| T rotate 90°, M mirror (images) | W289 | ✘; `Op::Rotate/Mirror` | keys | S |
| Align, spread, match, Ctrl+P tidy (annotations travel) | C206-233; `arrange.rs` | ✘; `arrange::plan`, `Op::Arrange` | UI | S |
| Right-click menu and Edit button, context-filtered | C194-317,629 | ✘ | all | M |
| Ctrl+V image: 360 px, centred, selected | I89; W812 | ✘; `import_bytes`, `add_new` | feature, handling | M |

**Drawing, notes, image study**

| GTK feature | Ref | Native / reuse | Missing | Size |
|---|---|---|---|---|
| Pen P (dot on click, 0.65 px spacing) | W457-479,673 | ✘; `Op::Stroke`, `simplify` | tool | M |
| Arrow A, rectangle R (tiny ones discarded) | W464,688,748 | ✘; ops, `arrow_head` | tools | S |
| Eraser E: 7 px ring, strokes/arrows/rects, one undo per sweep | I165; W668 | ✘; `erased_by` | tool | M |
| 6 swatches, custom picker, size 1/3/6/10, shown with draw tools; no recent colours | C10,106,599-612; W250 | ✘ | all | M |
| Note N: click or drag box, size from zoom | W437; I260; N130 | ✘; `note_bounds`, `Op::Note` | tool | M |
| In-place editor, IME, text undo; Ctrl+Enter/click-out saves, Esc cancels; double-click edits | N93-253; W512 | ✘; `note_layout`, `Frame.skip` | editor | L |
| Crop C: 8 handles, move frame, dim, Enter, Esc, click-out | W270,338,389,553; R296 | ✘; `crop_to`, `Frame.crop` | interaction | M |
| Picker I: original colour, toast, returns to draw tool | W231,445; R278 | ✘; `render::sample` | tool, worker | M |

**Boards and files**

| GTK feature | Ref | Native / reuse | Missing | Size |
|---|---|---|---|---|
| Add images Ctrl+O, folder Ctrl+I, progress, grid, skipped count | D12, D111; W760-811; `project.rs:210` | ◐ drops; button in progress | keys, folders, progress | M |
| Drop board to open | I365 | ✘ | route | S |
| New, Open, Save as, legacy `board.json` | D91-133 | ◐ Open; `archive::create` | New, Save as | M |
| Reopen last; else `Workspace.refdesk` | `project.rs:11,102` | ✘ | all | S |
| Export PNG Ctrl+E | R477; W834 | ✘; `render::export` | UI, worker | S |
| Autosave, "Saving…/Saved/Not saved", safe close | U159-193; W54-99 | ◐ in progress | verify | S |
| Second launch forwards/presents | U116-127 | ✘; locks | forward | M |
| Undo/redo buttons and keys | C553 | ✔ | — | — |

**Chrome and the rest**

| GTK feature | Ref | Native / reuse | Missing | Size |
|---|---|---|---|---|
| Icon toolbar, tooltips, active state, board menu, title, responsive | C545-597,742 | ◐ text buttons | most | M |
| Status: hints, selection path and pixels, counts | C806 | ◐ counts | rest | S |
| Toasts 2.4 s, incl. "Shared edit · Ctrl Z" | U182,238; R73 | ◐ error label | toasts | S |
| Spinner after 250 ms; placeholder, "Missing image" | C687; R215,438 | ◐ `Canvas::busy` | spinner; check placeholders | S |
| Welcome art, help `?` | `ui/welcome.rs`; C456 | ✘ | all | S |
| Search Ctrl+F, views, path groups, remove | V84-343 | ✘ UI; `save_view`, `save_group`, `focus_group` | dialog | M |
| Always on top | C330; `platform/pin.rs` | ✘ | X11/Windows | M |
| GPU setting | C439 | `settings` exists | see Q1 | S |
| Cmd on macOS | `platform.rs:160` | ✔ | labels | S |

## 2. Order
I have no usage data; this follows the GTK README's first-board flow and the effort involved.

1. Tool layer, box select, snapping, Space/H pan, Ctrl+A.
2. Resize handles.
3. Duplicate, copy/paste, z-order, rotate/mirror, arrange, context menu. These are cheap because the engine has them. Steps 2 and 3 can run in parallel.
4. Looking around: double-click return, image stepping, zoom keys, grayscale, grid, Tab.
5. Pen, arrow, rectangle, eraser, swatches.
6. Notes.
7. Crop and picker.
8. Reopen last, export, Save as, New. Reopen last is small and daily; do it early once `main.rs` is free.
9. Search, views, groups.
10. Always on top, help, remaining chrome.

## 3. Architecture
- **State:** tool state lives in `refdesk-ui`, so the web shell shares it and egui_kittest can test it.
- **Preview:** a gesture **does not mutate the document**. Item previews use `Frame.moved` and `Frame.top`. Handles, marquee, guides and the eraser ring use the egui painter.
- **Commit:** release emits one `Edit`, applied through one `Board::change` call, so one undo step. This is also where the person's authorship goes for separate undo.
- **AI during a drag:** MCP edits are accepted. On release, deltas apply by id to the *current* items; deleted ids are skipped. Saves never hold half a drag.
- **Note being typed:** if the AI deletes it, commit the text as a new note.

```rust
// core/src/edit.rs
pub enum Change { Move(Pt), Scale { origin: Pt, k: f64 }, Crop(Rect),
    NoteBox { bounds: Rect, min_height: Option<f64> }, Text(String) }
pub enum Edit { Add(Vec<Item>), Change(Vec<(u64, Change)>), Remove(Vec<u64>) }
impl Edit { pub fn apply(&self, items: &mut Vec<Item>) -> anyhow::Result<()>; }

// refdesk-ui/src/source.rs
pub trait BoardSource {
    fn items(&self) -> &Arc<Vec<Item>>;
    fn view(&self) -> View;
    fn set_view(&mut self, v: View);
    fn background(&self) -> Option<String>;
    fn selection(&self) -> &[u64];
    fn select(&mut self, ids: &[u64], add: bool);   // expands item groups
    fn toggle(&mut self, id: u64);
    fn apply(&mut self, edit: Edit);                // one undo step, assigns new ids
    fn fit(&mut self);
    fn focus_item(&mut self, id: u64);
    fn set_screen_size(&mut self, s: Pt);
    fn on_view_settled(&mut self) {}
}

// refdesk-ui/src/tools/mod.rs
pub enum Tool { Select, Hand, Pen, Arrow, Rect, Eraser, Note, Picker }
pub enum Gesture { Pan(Pan), Move(Move), Marquee(Marquee), Resize(Resize),
    Draw(Draw), Erase(Erase), Crop(CropDrag), NoteBox(NoteBox) }
pub struct ToolState { pub tool: Tool, pub color: String, pub weight: f64,
    pub gesture: Option<Gesture>, pub crop: Option<Cropping>, pub grid: bool, pub gray: bool }
pub struct Pointer { pub screen: Pt, pub world: Pt, pub shift: bool,
    pub free: bool, pub pan: bool, pub double: bool }
pub enum Input { Press(Pointer), Move(Pointer), Release(Pointer), Cancel }
pub enum Effect { Select(Vec<u64>, bool), Toggle(u64), View(View), Focus(Option<u64>),
    Apply(Edit), EditNote(Option<u64>, Rect), Sample(Pt) }
pub enum Mark { Outline(Rect), Handle(Rect), Marquee(Rect), Guide([Pt; 2]), Ring(Pt, f64) }
pub struct Preview { pub moved: HashMap<u64, Item>, pub top: Vec<Item>,
    pub marks: Vec<Mark>, pub cursor: egui::CursorIcon }
impl ToolState {
    pub fn input(&mut self, src: &dyn BoardSource, screen: Pt, i: Input) -> Vec<Effect>;
    pub fn preview(&self, src: &dyn BoardSource, screen: Pt, hover: Option<Pt>) -> Preview;
}
// refdesk-ui/src/command.rs
pub fn commands(ctx: &egui::Context, typing: bool) -> Vec<Command>;
```

**File split.** Step 1 declares every variant and creates the stubs, so later workers edit only their own files.
- `refdesk-ui/src/`: `lib.rs` (widget), `source.rs`, `command.rs`, `marks.rs`, `tools/{mod,select,resize,draw,erase,crop,note,pick}.rs`
- `refdesk/src/ui/`: `mod.rs` (layout only), `source.rs`, `actions.rs`, `menu.rs`, `clipboard.rs`, `toolbar.rs`, `status.rs`, `dialogs.rs`, `tests.rs`

## 4. Briefs
All three start after the current `ui.rs`, `host.rs` and engine work lands. If separate undo lands later, `apply` must still be the person's single entry point.

### Step 1: tool layer, box select, snapping (L)
- **Owns:** `core/src/edit.rs`, `engine/src/board/apply.rs` (plus `mod` lines), all of `refdesk-ui` (including the `refdesk-text` dependency), the `ui.rs` split, and the web shell's `BoardSource`.
- **Reuse:** `hit`, `touches`, `Board::{select,toggle,select_all,change}`, `snap::align`, `move_by`, `Frame.moved`.
- **Match:**
  - Press and marquee: W481-531, W584-600. Pan: W416, I247.
  - Move and snap: W601-667, `snap.rs:7-59`, I10-25. Set the radius to 5 px and add the on-screen check.
  - An unmoved drag adds no undo step (W729). Esc: I41-50. Keys are ignored mid-drag (I52). Visuals: R341-364, R447-464.
  - Keep double-click-empty to fit.
- **Tests:**
  - Port `ui/tests.rs:41,57` (move only), `79,104,120`.
  - An AI edit mid-drag survives, and release adds one undo step.
  - An item deleted mid-drag stays deleted.
  - Existing tests, `xtask layers` and `xtask wasm` pass.

### Step 2: resize handles (M)
- **Owns:** `tools/resize.rs` and handle painting in `marks.rs`.
- **Reuse:** `transform`, `scale_about`, `refdesk_text::note_bounds`.
- **Match:**
  - Hit areas (W351-381): corner offset 4 px; radius 11, or 5–11 on small images. Notes add width and height handles.
  - Drawing: R465-473. Cursors: I205-210.
  - Scale (W629-657): `k = 1 + (dx*w + dy*h)/(w²+h²)`, clamped 0.02–100, top-left fixed, all-or-nothing.
  - Note reflow: minimum width 3.5 × font size (W614-628).
- **GTK is silent on:**
  - Rotated items: handle on the outline box, uniform scale, `rot` kept.
  - Rotated notes: width/height follow local axes with the top-left corner fixed, as in Excalidraw.
  - Locked items: no handles.
- **Tests:**
  - A group scales as one undo step.
  - Hit areas at zoom 0.1, 1 and 8; a small image stays draggable.
  - Note reflow and minimum height; size limits; rotated anchor; Esc cancels.

### Step 3: selection commands (M)
- **Owns:** `ui/actions.rs`, `ui/menu.rs`, `ui/clipboard.rs`, and adding `clipboard` to eframe's features.
- **Reuse:** `duplicate`, `reorder`, `delete_selected`, `copy`/`paste`, `Op::{Rotate,Mirror,Arrange}` with `By::PERSON`, `import_bytes`, `add_new`.
- **Match:**
  - Commands: W279-314. Rotate and mirror affect images only; arrange needs two or more.
  - Menu (C194-317): right-click moving ≤4 px; selects the item under the pointer unless already selected.
  - Image paste: W812-833.
- **Input trap:** Ctrl+C/V arrive as `Event::Copy`, `Paste` or `PasteImage`, not key events.
- **Item copy/paste (new, you asked for it):** keep the `Clip` in the app and put a marker on the system clipboard. Gathering and PNG encoding run on a worker.
- **Tests:**
  - Each command is one undo step.
  - Send-back keeps order (`tests.rs:132`).
  - Image paste lands centred at 360/zoom wide; item paste copies.
  - Right-click keeps a multi-selection; right-drag opens no menu.
  - Keys do nothing while typing.

## 5. Decided by the owner

1. No GPU acceleration switch: the native window always draws through wgpu.
2. AI edits are accepted while the person drags or crops, as gestures apply on release. A note being typed stays protected.
3. Pictures and selections resize from all four corners, with the opposite corner fixed. (GTK had only the bottom right.)
4. An empty board shows a short welcome text, not the drawn landscape.
5. The navigator's saved "groups" are shown as "sets", because items can also be grouped to move together. The file
   format and the MCP names stay as they are.

Also decided: dragging on empty board selects with a box, as in GTK; Space, the hand tool and the middle or right button
pan. Copy and paste of items is added. A free rotate handle can wait. Undo is separate for the person and the AI.
