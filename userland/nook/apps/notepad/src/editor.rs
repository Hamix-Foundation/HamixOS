use alloc::format;
use alloc::string::String;
use alloc::vec;

use hxdisplay::{Connection, WindowError};
use hxrt::println;
use nook_ui::app::{AppWindow, FileMode, Frame, Menu, MenuItem, parent_of};
use nook_ui::{NodeId, Response, Spec, icons};

use crate::document::Document;

const WIDTH: u32 = 720;
const HEIGHT: u32 = 460;
const SHADOW_MARGIN: u32 = 24;

const NEW: u32 = 1;
const SAVE: u32 = 2;
const QUIT: u32 = 3;
const CUT: u32 = 4;
const COPY: u32 = 5;
const PASTE: u32 = 6;
const SELECT_ALL: u32 = 7;
const ABOUT: u32 = 8;
const OPEN: u32 = 9;
const SAVE_AS: u32 = 10;
const UNDO: u32 = 11;
const REDO: u32 = 12;

const ASK_SAVE: u32 = 1;
const ABOUT_DIALOG: u32 = 2;
const OPEN_DIALOG: u32 = 3;
const SAVE_AS_DIALOG: u32 = 4;
const ACCEPTED: usize = 0;
const SAVE_ANSWER: usize = 2;
const DISCARD_ANSWER: usize = 0;

pub enum Next {
    Stay,
    Quit,
}

struct Tools {
    new: NodeId,
    save: NodeId,
    cut: NodeId,
    copy: NodeId,
    paste: NodeId,
}

pub struct Notepad<'c> {
    pub window: AppWindow<'c>,
    document: Document,
    editor: NodeId,
    name: NodeId,
    tools: Tools,
    position: NodeId,
    status: NodeId,
}

fn menus() -> vec::Vec<Menu> {
    vec![
        Menu::new("File")
            .item(MenuItem::action("New", NEW).shortcut('n').icon(&icons::NEW))
            .item(MenuItem::action("Open…", OPEN).shortcut('o').icon(&icons::OPEN))
            .item(MenuItem::action("Save", SAVE).shortcut('s').icon(&icons::SAVE))
            .item(MenuItem::action("Save As…", SAVE_AS))
            .separator()
            .item(MenuItem::action("Quit", QUIT).shortcut('q')),
        Menu::new("Edit")
            .item(MenuItem::action("Undo", UNDO).shortcut('z'))
            .item(MenuItem::action("Redo", REDO).shortcut('y'))
            .separator()
            .item(MenuItem::action("Cut", CUT).shortcut('x').icon(&icons::CUT))
            .item(MenuItem::action("Copy", COPY).shortcut('c').icon(&icons::COPY))
            .item(MenuItem::action("Paste", PASTE).shortcut('v').icon(&icons::PASTE))
            .separator()
            .item(MenuItem::action("Select All", SELECT_ALL).shortcut('a')),
        Menu::new("Help").item(MenuItem::action("About Notepad", ABOUT).icon(&icons::ABOUT)),
    ]
}

impl<'c> Notepad<'c> {
    pub fn open(connection: &'c Connection) -> Result<Self, WindowError> {
        let document = Document::from_arguments();
        let title = document.title();
        let frame = Frame {
            class: "notepad",
            title: Some(&title),
            width: WIDTH,
            height: HEIGHT,
            margin: SHADOW_MARGIN,
            resizable: true,
        };
        let mut window = AppWindow::open(connection, frame)?;
        window.set_brand("Notepad", &icons::NOTEPAD);
        window.set_menu(menus());
        let (content, toolbar) = (window.content(), window.header());
        let text = document.load();
        let ui = window.ui();
        let name = ui.add(
            toolbar,
            Spec::label(&document.label()).class("document").grow(1).shrink(),
        );
        let tools = Tools {
            new: ui.add_tool(toolbar, &icons::NEW, "New document (Ctrl+N)"),
            save: ui.add_tool(toolbar, &icons::SAVE, "Save (Ctrl+S)"),
            cut: ui.add_tool(toolbar, &icons::CUT, "Cut (Ctrl+X)"),
            copy: ui.add_tool(toolbar, &icons::COPY, "Copy (Ctrl+C)"),
            paste: ui.add_tool(toolbar, &icons::PASTE, "Paste (Ctrl+V)"),
        };
        let editor = ui.add(content, Spec::editor(&text).grow(1));
        let bar = ui.add_statusbar(content);
        let status = ui.add(bar, Spec::label("").grow(1));
        let position = ui.add(bar, Spec::label("Ln 1, Col 1").class("position"));
        ui.focus(editor);
        Ok(Self {
            window,
            document,
            editor,
            name,
            tools,
            position,
            status,
        })
    }

    pub fn path(&self) -> &str {
        &self.document.path
    }

    fn mark(&mut self, modified: bool) {
        if self.document.modified != modified {
            self.document.modified = modified;
            self.show_name();
        }
    }

    fn show_name(&mut self) {
        self.window.set_title(&self.document.title());
        self.window.ui().set_text(self.name, &self.document.label());
    }

    fn say(&mut self, text: &str) {
        self.window.ui().set_text(self.status, text);
    }

    fn save(&mut self) {
        let text = String::from(self.window.ui().text(self.editor));
        match self.document.save(&text) {
            Ok(()) => {
                println!("nook-notepad: saved {} bytes to {}", text.len(), self.document.path);
                self.show_name();
                self.say("Saved");
            }
            Err(e) => {
                println!("nook-notepad: cannot save {}: {e:?}", self.document.path);
                self.say("Cannot save");
            }
        }
    }

    fn choose(&mut self, id: u32, mode: FileMode, title: &str) {
        let directory = parent_of(&self.document.path);
        let name = String::from(self.document.name());
        match self.window.choose_file(id, mode, title, &directory, &name) {
            Ok(()) => println!("nook-notepad: choosing a file in {directory}"),
            Err(e) => println!("nook-notepad: cannot open the file chooser: {e:?}"),
        }
    }

    fn chosen(&mut self, id: u32) {
        let Some(path) = self.window.take_chosen_file() else {
            return;
        };
        self.document.path = path;
        match id {
            OPEN_DIALOG => {
                let text = self.document.load();
                self.window.ui().set_text(self.editor, &text);
                self.document.modified = false;
                self.show_name();
                println!("nook-notepad: opened {}", self.document.path);
            }
            _ => self.save(),
        }
    }

    fn clear(&mut self) {
        self.window.ui().set_text(self.editor, "");
        self.mark(true);
        self.say("");
    }

    fn show_position(&mut self) {
        let (row, column) = self.window.ui().caret(self.editor);
        let text = format!("Ln {}, Col {}", row + 1, column + 1);
        self.window.ui().set_text(self.position, &text);
    }

    fn edit(&mut self, letter: char) {
        self.window.ui().focus(self.editor);
        if let Some(Response::Changed(_)) = self.window.clipboard_command(letter) {
            self.mark(true);
        }
    }

    fn ask_to_save(&mut self) -> Next {
        if !self.document.modified {
            return Next::Quit;
        }
        let question = format!("Save the changes to {} before closing?", self.document.name());
        match self
            .window
            .message(ASK_SAVE, "Notepad", &question, &["Don't Save", "Cancel", "Save"])
        {
            Ok(()) => {
                println!("nook-notepad: asking to save");
                Next::Stay
            }
            Err(e) => {
                println!("nook-notepad: cannot ask about unsaved changes: {e:?}");
                Next::Quit
            }
        }
    }

    fn command(&mut self, command: u32) -> Next {
        match command {
            NEW => self.clear(),
            SAVE => self.save(),
            OPEN if self.document.modified => self.say("Save or discard the changes before opening another file"),
            OPEN => self.choose(OPEN_DIALOG, FileMode::Open, "Open"),
            SAVE_AS => self.choose(SAVE_AS_DIALOG, FileMode::Save, "Save As"),
            QUIT => return self.ask_to_save(),
            UNDO => self.edit('z'),
            REDO => self.edit('y'),
            CUT => self.edit('x'),
            COPY => self.edit('c'),
            PASTE => self.edit('v'),
            SELECT_ALL => self.edit('a'),
            ABOUT => {
                let text = "A plain text editor for HamixOS, built with nook-ui.";
                if let Err(e) = self.window.message(ABOUT_DIALOG, "About Notepad", text, &["Close"]) {
                    println!("nook-notepad: cannot show the about box: {e:?}");
                }
            }
            _ => {}
        }
        Next::Stay
    }

    pub fn respond(&mut self, response: Response) -> Next {
        let next = match response {
            Response::Close => self.ask_to_save(),
            Response::Menu(command) => self.command(command),
            Response::Dialog(ASK_SAVE, SAVE_ANSWER) => {
                self.save();
                Next::Quit
            }
            Response::Dialog(ASK_SAVE, DISCARD_ANSWER) => Next::Quit,
            Response::Dialog(id @ (OPEN_DIALOG | SAVE_AS_DIALOG), ACCEPTED) => {
                self.chosen(id);
                Next::Stay
            }
            Response::Clicked(id) if id == self.tools.new => self.command(NEW),
            Response::Clicked(id) if id == self.tools.save => self.command(SAVE),
            Response::Clicked(id) if id == self.tools.cut => self.command(CUT),
            Response::Clicked(id) if id == self.tools.copy => self.command(COPY),
            Response::Clicked(id) if id == self.tools.paste => self.command(PASTE),
            Response::Changed(_) => {
                self.mark(true);
                self.say("");
                Next::Stay
            }
            _ => Next::Stay,
        };
        self.show_position();
        next
    }
}
