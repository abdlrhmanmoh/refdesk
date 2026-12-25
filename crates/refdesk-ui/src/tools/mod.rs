//! The tools. A tool is a [`Handler`] that keeps its own state: it is told
//! where the pointer is pressed, dragged and released, answers with
//! [`Effect`]s, and shows what it is doing through [`Preview`]. The items are
//! not changed until it asks for that with [`Effect::Apply`].

mod crop;
mod draw;
mod erase;
mod note;
mod pan;
mod pick;
mod resize;
mod select;

pub(crate) use crop::croppable;

use crate::{Area, BoardSource, Mark};
use refdesk_core::{Edit, Item, Pt, View};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tool {
    #[default]
    Select,
    Hand,
    Pen,
    Arrow,
    Rect,
    /// The other shape of the rectangle tool: see [`ToolState::choose`].
    Ellipse,
    Eraser,
    Note,
    /// Point at a spot, to say something about it.
    Comment,
    Picker,
    Crop,
}

impl Tool {
    fn handler(self) -> Box<dyn Handler> {
        match self {
            Tool::Select => Box::new(select::Select::default()),
            Tool::Hand => Box::new(pan::Pan::default()),
            Tool::Pen | Tool::Arrow | Tool::Rect | Tool::Ellipse => Box::new(draw::Draw::default()),
            Tool::Eraser => Box::new(erase::Eraser::default()),
            Tool::Note => Box::new(note::Note::default()),
            Tool::Comment => Box::new(pick::Place),
            Tool::Picker => Box::new(pick::Picker),
            // Without a picture it ends at once: see `ToolState::crop`.
            Tool::Crop => Box::new(crop::Crop::default()),
        }
    }
}

/// The pointer over the board.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    /// See [`Area::pixel`].
    pub screen: Pt,
    pub world: Pt,
    pub shift: bool,
    /// Ctrl (Cmd on macOS): no snapping.
    pub free: bool,
    /// The middle or right button, or Space held: this drag moves the view.
    pub pan: bool,
}

/// What a tool sees of the board.
pub struct Cx<'a> {
    pub source: &'a dyn BoardSource,
    pub area: Area,
    pub tool: Tool,
    pub color: &'a str,
    pub weight: f64,
    pub letters: f64,
    pub opacity: f64,
    pub plain: bool,
}

impl Cx<'_> {
    /// Points to a board unit, for handles and how near counts. What is drawn on
    /// the board goes by the view's own zoom, which no setting changes.
    fn zoom(&self) -> f64 {
        self.area.zoom(self.source.view())
    }
}

/// What a tool asks to have done.
#[derive(Debug)]
pub enum Effect {
    /// See [`BoardSource::select`].
    Select(Vec<u64>, bool),
    Toggle(u64),
    View(View),
    ViewSettled,
    /// Frame one item, or the whole board.
    Focus(Option<u64>),
    /// Frame an image, or go back when it is the one framed. The second value
    /// is the selection to return to, if it is known.
    Visit(u64, Option<Vec<u64>>),
    Apply(Edit),
    /// Type in place into this note; id 0 for one that is not on the board yet.
    Write(Box<Item>),
    /// Change to another tool.
    Tool(Tool),
    /// Find the color of the originals at this board point. See
    /// [`crate::BoardWidget::take_sample`].
    Sample(Pt),
    /// The person wants to say something about this board point. See
    /// [`crate::BoardWidget::take_place`].
    Place(Pt),
    /// Open the address of a link. See [`crate::BoardWidget::take_link`].
    Open(Arc<str>),
    /// Crop this picture.
    Crop(u64),
}

/// What to show over the board.
#[derive(Default)]
pub struct Preview {
    /// Shown instead of the items with these ids.
    pub moved: HashMap<u64, Item>,
    /// Items left out, such as what an eraser has swept away.
    pub removed: HashSet<u64>,
    /// Drawn above the board.
    pub top: Vec<Item>,
    pub marks: Vec<Mark>,
    /// The picture being cropped, shown whole.
    pub crop: Option<refdesk_canvas::Crop>,
    pub cursor: egui::CursorIcon,
    /// The address of the link under the pointer, which a click would not open.
    pub link: Option<Arc<str>>,
}

/// One tool. Everything does nothing unless a tool says otherwise. Presses that
/// move the view never get here.
pub trait Handler {
    fn press(&mut self, _cx: &Cx, _p: Pointer) -> Vec<Effect> {
        vec![]
    }
    /// The pointer or a modifier changed while the button is down.
    fn drag(&mut self, _cx: &Cx, _p: Pointer) -> Vec<Effect> {
        vec![]
    }
    fn release(&mut self, _cx: &Cx, _p: Pointer) -> Vec<Effect> {
        vec![]
    }
    fn double_click(&mut self, _cx: &Cx, _p: Pointer) -> Vec<Effect> {
        vec![]
    }
    /// Enter was pressed while no button was down.
    fn enter(&mut self, _cx: &Cx) -> Vec<Effect> {
        vec![]
    }
    /// Called before each frame's gestures: the board may have changed under
    /// the tool, as when an AI deletes what it works on.
    fn check(&mut self, _cx: &Cx) -> Vec<Effect> {
        vec![]
    }
    /// Drop the gesture in progress.
    fn cancel(&mut self) {}
    /// `hover` is the pointer over the board when no button is down.
    fn preview(&self, _cx: &Cx, _hover: Option<Pointer>, _out: &mut Preview) {}
}

#[derive(Clone, Copy, Debug)]
pub enum Input {
    Press(Pointer),
    Move(Pointer),
    Release(Pointer),
    DoubleClick(Pointer),
    Enter,
    /// A frame begins.
    Check,
}

struct Held {
    panning: bool,
    last: Pointer,
}

/// The tool in use and the gesture under way.
pub struct ToolState {
    /// For drawing tools.
    pub color: String,
    /// The width of lines on the screen, in points.
    pub weight: f64,
    /// The size of a note's letters on the screen, in points.
    pub letters: f64,
    pub opacity: f64,
    /// Notes without paper.
    pub plain: bool,
    tool: Tool,
    handler: Box<dyn Handler>,
    pan: pan::Pan,
    held: Option<Held>,
    /// What the rectangle tool draws, also while another tool is in use.
    rect_or_ellipse: Tool,
    /// The drawing tool to go back to once a color is picked.
    after_pick: Tool,
    /// The picture that the crop tool is on.
    pub(crate) cropped: Option<u64>,
}

impl Default for ToolState {
    fn default() -> Self {
        Self {
            color: refdesk_core::CORAL.into(),
            weight: 3.,
            letters: 18.,
            opacity: 1.,
            plain: false,
            tool: Tool::default(),
            handler: Tool::default().handler(),
            pan: pan::Pan::default(),
            held: None,
            rect_or_ellipse: Tool::Rect,
            after_pick: Tool::Pen,
            cropped: None,
        }
    }
}

impl ToolState {
    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// `Rect` or `Ellipse`, whichever the rectangle tool draws.
    pub fn rect_or_ellipse(&self) -> Tool {
        self.rect_or_ellipse
    }

    /// Take a tool by its key or button. The rectangle's, once more while it is
    /// in use, changes between rectangles and ellipses.
    pub(crate) fn choose(&mut self, tool: Tool) {
        if tool == Tool::Rect {
            if self.tool == self.rect_or_ellipse {
                self.rect_or_ellipse = match self.tool {
                    Tool::Rect => Tool::Ellipse,
                    _ => Tool::Rect,
                };
            }
            self.set_tool(self.rect_or_ellipse);
        } else {
            self.set_tool(tool);
        }
    }

    pub fn set_tool(&mut self, tool: Tool) {
        if matches!(tool, Tool::Rect | Tool::Ellipse) {
            self.rect_or_ellipse = tool;
        }
        if tool != self.tool {
            if tool == Tool::Picker {
                // As in GTK: only these are worth going back to.
                self.after_pick = match self.tool {
                    Tool::Arrow | Tool::Rect | Tool::Ellipse | Tool::Note => self.tool,
                    _ => Tool::Pen,
                };
            }
            self.cancel();
            self.tool = tool;
            self.handler = tool.handler();
        }
    }

    /// Crop the picture with this id, or the one that is clicked next.
    pub(crate) fn crop(&mut self, id: Option<u64>) {
        self.set_tool(Tool::Crop);
        self.cropped = id;
        self.handler = Box::new(crop::Crop::new(id));
    }

    pub(crate) fn after_pick(&self) -> Tool {
        self.after_pick
    }

    /// The pointer of the gesture under way, if a button is down on the board.
    pub fn held(&self) -> Option<Pointer> {
        self.held.as_ref().map(|h| h.last)
    }

    /// Drop the gesture under way without effect.
    pub fn cancel(&mut self) {
        self.held = None;
        self.handler.cancel();
        self.pan.cancel();
    }

    pub fn input(&mut self, source: &dyn BoardSource, area: Area, input: Input) -> Vec<Effect> {
        let cx = Cx {
            source,
            area,
            tool: self.tool,
            color: &self.color,
            weight: self.weight,
            letters: self.letters,
            opacity: self.opacity,
            plain: self.plain,
        };
        match input {
            Input::Press(p) => {
                if self.held.is_some() {
                    return vec![];
                }
                let panning = p.pan || self.tool == Tool::Hand;
                self.held = Some(Held { panning, last: p });
                if panning {
                    self.pan.press(&cx, p)
                } else {
                    self.handler.press(&cx, p)
                }
            }
            Input::Move(p) => match &mut self.held {
                Some(held) if held.last != p => {
                    held.last = p;
                    if held.panning {
                        self.pan.drag(&cx, p)
                    } else {
                        self.handler.drag(&cx, p)
                    }
                }
                _ => vec![],
            },
            Input::Release(p) => match self.held.take() {
                Some(Held { panning: true, .. }) => self.pan.release(&cx, p),
                Some(_) => self.handler.release(&cx, p),
                None => vec![],
            },
            Input::DoubleClick(p) if !p.pan => self.handler.double_click(&cx, p),
            Input::DoubleClick(_) => vec![],
            Input::Enter if self.held.is_none() => self.handler.enter(&cx),
            Input::Enter => vec![],
            Input::Check => self.handler.check(&cx),
        }
    }

    /// `space` is whether Space is held; `hover` is the pointer when no button
    /// is down, so a tool can show the cursor it would act with.
    pub fn preview(
        &self,
        source: &dyn BoardSource,
        area: Area,
        space: bool,
        hover: Option<Pointer>,
    ) -> Preview {
        let cx = Cx {
            source,
            area,
            tool: self.tool,
            color: &self.color,
            weight: self.weight,
            letters: self.letters,
            opacity: self.opacity,
            plain: self.plain,
        };
        let mut out = Preview::default();
        self.handler.preview(&cx, hover, &mut out);
        match &self.held {
            Some(held) if held.panning => out.cursor = egui::CursorIcon::Grabbing,
            _ if space => out.cursor = egui::CursorIcon::Grab,
            _ => {}
        }
        out
    }
}
