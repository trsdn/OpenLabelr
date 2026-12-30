//! The native macOS menu bar. Its items send `Command`s to the app, which runs the same
//! code as the keyboard shortcuts. Only keys that are no text-editing keys carry a native
//! accelerator (macOS then keeps them from the window, so nothing fires twice); ⌘Z, ⇧⌘Z, ⌘D and
//! ⌘V stay with egui so that text fields keep their own undo and paste.

use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use std::sync::mpsc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Command {
    New,
    Import,
    Save,
    Print,
    Undo,
    Redo,
    Duplicate,
    Paste,
    Templates,
    History,
    Find,
    Settings,
    Update,
    Quit,
}

const ITEMS: &[(Command, &str, &str, Option<(Modifiers, Code)>)] = &[
    (Command::New, "new", "Neu", Some((Modifiers::META, Code::KeyN))),
    (Command::Import, "import", "Importieren…", None),
    (Command::Save, "save", "Als Vorlage speichern", Some((Modifiers::META, Code::KeyS))),
    (Command::Print, "print", "Drucken", Some((Modifiers::META, Code::KeyP))),
    (Command::Undo, "undo", "Widerrufen (⌘Z)", None),
    (Command::Redo, "redo", "Wiederholen (⇧⌘Z)", None),
    (Command::Duplicate, "duplicate", "Duplizieren (⌘D)", None),
    (Command::Paste, "paste", "Einsetzen (⌘V)", None),
    (Command::Templates, "templates", "Vorlagen", Some((Modifiers::META, Code::Digit1))),
    (Command::History, "history", "Verlauf", Some((Modifiers::META, Code::Digit2))),
    (Command::Find, "find", "Suchen", Some((Modifiers::META, Code::KeyF))),
    (Command::Settings, "settings", "Einstellungen…", Some((Modifiers::META, Code::Comma))),
    (Command::Update, "update", "Nach Updates suchen…", None),
    (Command::Quit, "quit", "Beenden", Some((Modifiers::META, Code::KeyQ))),
];

fn command(id: &str) -> Option<Command> {
    ITEMS.iter().find(|(_, name, ..)| *name == id).map(|(c, ..)| *c)
}

/// Build the menu bar and return the stream of chosen commands. Call on the main thread
/// once the application exists; `wake` runs after each choice so the UI notices it.
pub fn install(wake: impl Fn() + Send + Sync + 'static) -> anyhow::Result<mpsc::Receiver<Command>> {
    let item = |c: Command| {
        let (_, id, text, key) = ITEMS.iter().find(|(x, ..)| *x == c).expect("every command has an item");
        MenuItem::with_id(*id, text, true, key.map(|(m, k)| Accelerator::new(m, k)))
    };
    let menu = Menu::new();
    let sep = || PredefinedMenuItem::separator();
    let app = Submenu::with_items(
        "OpenLabelr",
        true,
        &[
            &PredefinedMenuItem::about(Some("Über OpenLabelr"), None),
            &item(Command::Update),
            &sep(),
            &item(Command::Settings),
            &sep(),
            &PredefinedMenuItem::hide(Some("OpenLabelr ausblenden")),
            &PredefinedMenuItem::hide_others(Some("Andere ausblenden")),
            &PredefinedMenuItem::show_all(Some("Alle einblenden")),
            &sep(),
            &item(Command::Quit),
        ],
    )?;
    let file = Submenu::with_items("Ablage", true, &[&item(Command::New), &item(Command::Import), &item(Command::Save), &sep(), &item(Command::Print)])?;
    let edit = Submenu::with_items("Bearbeiten", true, &[&item(Command::Undo), &item(Command::Redo), &sep(), &item(Command::Duplicate), &item(Command::Paste)])?;
    let view = Submenu::with_items("Darstellung", true, &[&item(Command::Templates), &item(Command::History), &item(Command::Find)])?;
    menu.append_items(&[&app, &file, &edit, &view])?;
    let (tx, rx) = mpsc::channel();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        if let Some(c) = command(&event.id.0) {
            let _ = tx.send(c);
            wake();
        }
    })));
    menu.init_for_nsapp();
    // The menu belongs to the application for as long as it runs.
    std::mem::forget(menu);
    Ok(rx)
}
