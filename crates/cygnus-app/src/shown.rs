//! What the view shows of a design. Every open design keeps its own, so that it is there at once.

use crate::document::Document;
use crate::engine::{Extent, Mode, Result3d, Step};
use crate::measure::Shape;
use cygnus_render::{Cut, Scene};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// A design as it was when it was run.
#[derive(Clone)]
pub struct Source {
    pub run: u64,
    pub doc: Weak<Document>,
    pub text: String,
    pub values: Option<Vec<(String, String)>>,
    /// What came of it.
    pub extent: Option<Extent>,
    pub seconds: Option<f64>,
}

#[derive(Default)]
pub struct Shown {
    pub scene: RefCell<Rc<Scene>>,
    /// Nothing if it has not been shown yet.
    pub mode: Cell<Option<Mode>>,
    /// The colours it was made with.
    pub look: RefCell<String>,
    /// What each part of it came from.
    pub traces: RefCell<Vec<Vec<Step>>>,
    /// What the last preview and rendering are of.
    pub preview: RefCell<Option<Source>>,
    pub render: RefCell<Option<Source>>,
    /// What was rendered.
    pub result: Cell<Option<Result3d>>,
    pub shape: RefCell<Option<Shape>>,
    /// Where it is cut open, while another design is in front.
    pub cut: Cell<Option<Cut>>,
    /// How many problems the user has been told of.
    pub told: Cell<usize>,
}

impl Shown {
    pub fn source(&self, mode: Mode) -> &RefCell<Option<Source>> {
        if mode == Mode::Rendered { &self.render } else { &self.preview }
    }

    /// The design that is in the view.
    pub fn now(&self) -> Option<Source> {
        self.source(self.mode.get()?).borrow().clone()
    }

    pub fn extent(&self) -> Option<Extent> {
        self.source(self.mode.get()?).borrow().as_ref()?.extent
    }
}
