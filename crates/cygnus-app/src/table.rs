//! Lists with columns.

use crate::ui;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};

type OnRow = Box<dyn Fn(usize)>;

/// How a row looks besides its text.
#[derive(Clone, Default)]
pub struct Look {
    pub font: Option<Retained<NSFont>>,
    /// The first column in this font.
    pub first: usize,
    pub color: Option<Retained<NSColor>>,
    pub back: Option<Retained<NSColor>>,
}

#[derive(Default)]
pub struct Rows {
    rows: RefCell<Vec<Vec<String>>>,
    looks: RefCell<Vec<Look>>,
    selected: RefCell<Option<OnRow>>,
    opened: RefCell<Option<OnRow>>,
    clicked: RefCell<Option<OnRow>>,
    quiet: Cell<bool>,
}

define_class!(
    /// A table in which the return key does the same as a double click.
    #[unsafe(super(NSTableView, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADGrid"]
    pub struct Grid;

    unsafe impl NSObjectProtocol for Grid {}

    impl Grid {
        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            if matches!(e.keyCode(), 36 | 76) && self.selectedRow() >= 0 {
                // SAFETY: the target is the source, which knows this.
                unsafe { self.sendAction_to(Some(sel!(enter:)), self.target().as_deref()) };
            } else {
                let _: () = unsafe { msg_send![super(self), keyDown: e] };
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADRows"]
    #[ivars = Rows]
    struct Source;

    unsafe impl NSObjectProtocol for Source {}

    unsafe impl NSTableViewDataSource for Source {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn count(&self, _: &NSTableView) -> NSInteger {
            self.ivars().rows.borrow().len() as NSInteger
        }
    }

    unsafe impl NSControlTextEditingDelegate for Source {}

    unsafe impl NSTableViewDelegate for Source {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn cell(&self, table: &NSTableView, column: Option<&NSTableColumn>, row: NSInteger) -> Option<Retained<NSView>> {
            self.label(table, column, row as usize)
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, n: &NSNotification) {
            let table = n.object().and_then(|o| o.downcast::<NSTableView>().ok());
            let row = table.and_then(|t| usize::try_from(t.selectedRow()).ok());
            if let (Some(row), Some(f), false) = (row, &*self.ivars().selected.borrow(), self.ivars().quiet.get()) {
                f(row);
            }
        }
    }

    impl Source {
        #[unsafe(method(click:))]
        fn click(&self, table: &NSTableView) {
            if let (Ok(row), Some(f)) = (usize::try_from(table.clickedRow()), &*self.ivars().clicked.borrow()) {
                f(row);
            }
        }

        #[unsafe(method(enter:))]
        fn enter(&self, table: &NSTableView) {
            if let (Ok(row), Some(f)) = (usize::try_from(table.selectedRow()), &*self.ivars().opened.borrow()) {
                f(row);
            }
        }

        #[unsafe(method(open:))]
        fn open(&self, table: &NSTableView) {
            if let (Ok(row), Some(f)) = (usize::try_from(table.clickedRow()), &*self.ivars().opened.borrow()) {
                f(row);
            }
        }
    }
);

impl Source {
    fn label(&self, table: &NSTableView, column: Option<&NSTableColumn>, row: usize) -> Option<Retained<NSView>> {
        let s = self.ivars();
        let index = column.map_or(0, |c| table.columnWithIdentifier(&c.identifier()).max(0) as usize);
        let rows = s.rows.borrow();
        let text = rows.get(row)?.get(index)?;
        let id = ui::ns("cell");
        // SAFETY: only labels are made with this identifier.
        let old = unsafe { table.makeViewWithIdentifier_owner(&id, None) };
        let label = old.and_then(|v| v.downcast::<NSTextField>().ok()).unwrap_or_else(|| {
            let l = NSTextField::labelWithString(&ui::ns(""), ui::mtm());
            l.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            l.setIdentifier(Some(&id));
            l
        });
        label.setStringValue(&ui::ns(text));
        let (looks, common) = (s.looks.borrow(), Look::default());
        let own = looks.get(row).unwrap_or(&common);
        label.setFont(Some(&own.font.clone().filter(|_| index >= own.first).unwrap_or_else(|| ui::interface_font(0.0, false))));
        label.setTextColor(Some(&own.color.clone().unwrap_or_else(NSColor::labelColor)));
        label.setDrawsBackground(own.back.is_some());
        label.setBackgroundColor(own.back.as_deref());
        label.setToolTip(Some(&ui::ns(text)));
        Some(label.into_super().into_super())
    }
}

#[derive(Clone)]
pub struct Table {
    pub scroll: Retained<NSScrollView>,
    pub view: Retained<Grid>,
    source: Retained<Source>,
}

impl Table {
    /// Columns with their widths. Without a name there are no headers.
    pub fn new(columns: &[(&str, f64)]) -> Table {
        let source = Source::alloc(ui::mtm()).set_ivars(Rows::default());
        let source: Retained<Source> = unsafe { msg_send![super(source), init] };
        let view = Grid::alloc(ui::mtm()).set_ivars(());
        // SAFETY: this is how a view is initialised.
        let view: Retained<Grid> = unsafe { msg_send![super(view), initWithFrame: NSRect::ZERO] };
        for (i, (name, width)) in columns.iter().enumerate() {
            let c = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(ui::mtm()), &ui::ns(&i.to_string()));
            c.setTitle(&ui::ns(&crate::i18n::tr(name)));
            c.setWidth(*width);
            view.addTableColumn(&c);
        }
        if columns.iter().all(|c| c.0.is_empty()) {
            view.setHeaderView(None);
        } else if let Some(h) = view.headerView() {
            // One without a size is left out when the views are arranged.
            h.setFrameSize(NSSize::new(columns.iter().map(|c| c.1).sum(), ui::row_height() + 6.0));
        }
        view.setUsesAlternatingRowBackgroundColors(false);
        view.setStyle(NSTableViewStyle::Plain);
        view.setBackgroundColor(&NSColor::clearColor());
        view.setRowHeight(ui::row_height());
        // SAFETY: the source has the right type and is kept with the table.
        unsafe {
            view.setDataSource(Some(ProtocolObject::from_ref(&*source)));
            view.setDelegate(Some(ProtocolObject::from_ref(&*source)));
            view.setTarget(Some(&source));
            view.setAction(Some(sel!(click:)));
            view.setDoubleAction(Some(sel!(open:)));
        }
        ui::attach(&view, sel!(open:), &source);
        let scroll = NSScrollView::new(ui::mtm());
        scroll.setHasVerticalScroller(true);
        scroll.setHasHorizontalScroller(columns.len() > 1);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        scroll.setDocumentView(Some(&view));
        Table { scroll, view, source }
    }

    pub fn set(&self, rows: Vec<Vec<String>>, looks: Vec<Look>) {
        let s = self.source.ivars();
        *s.rows.borrow_mut() = rows;
        *s.looks.borrow_mut() = looks;
        self.view.reloadData();
    }

    pub fn row(&self, i: usize) -> Option<Vec<String>> {
        self.source.ivars().rows.borrow().get(i).cloned()
    }

    pub fn len(&self) -> usize {
        self.source.ivars().rows.borrow().len()
    }

    pub fn selected(&self) -> Option<usize> {
        usize::try_from(self.view.selectedRow()).ok()
    }

    /// Does not count as a choice by the user.
    pub fn select(&self, row: usize) {
        self.source.ivars().quiet.set(true);
        self.view.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(row), false);
        self.view.scrollRowToVisible(row as isize);
        self.source.ivars().quiet.set(false);
    }

    pub fn on_select(&self, f: impl Fn(usize) + 'static) {
        *self.source.ivars().selected.borrow_mut() = Some(Box::new(f));
    }

    /// A single click, but not a choice with the keyboard.
    pub fn on_click(&self, f: impl Fn(usize) + 'static) {
        *self.source.ivars().clicked.borrow_mut() = Some(Box::new(f));
    }

    pub fn on_open(&self, f: impl Fn(usize) + 'static) {
        *self.source.ivars().opened.borrow_mut() = Some(Box::new(f));
    }
}
