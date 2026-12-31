//! AppKit owns the menu bar. Dispatch actions on the next egui frame.
use crate::transfers::Exists;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
use objc2_foundation::{NSObject, NSString};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Settings,
    Quit,
    SiteManager,
    ImportEftipi,
    ExportSites,
    ImportFileZilla,
    ChooseFileZilla,
    ImportSsh,
    NewTab,
    CloseTab,
    CloseSettings,
    Reconnect,
    Disconnect,
    StopEditing(String),
    Policy(Exists),
    CancelAll,
    ClearFinished,
    RetryFailed,
    AddBookmark,
    GoTo(usize),
    Remove(usize),
    MessageLog,
    Equalize,
    Find,
    Compare,
    Sync,
    Refresh,
}

#[derive(PartialEq, Eq)]
pub struct State {
    pub blocked: bool,
    pub settings: bool,
    pub typing: bool,
    pub reconnect: bool,
    pub connected: bool,
    pub edits: Vec<String>,
    pub policy: Exists,
    pub cancellable: bool,
    pub bookmarks: Vec<(usize, String)>,
    pub log: bool,
    pub compare: bool,
    pub sync: bool,
}

define_class!(
    // SAFETY: AppKit invokes the action on the main thread.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = (egui::Context, Action)]
    struct EftipiMenuTarget;

    impl EftipiMenuTarget {
        #[unsafe(method(performEftipiAction:))]
        fn perform(&self, _sender: &AnyObject) {
            let (ctx, action) = self.ivars();
            match action {
                Action::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                _ => request(ctx, action.clone()),
            }
        }
    }
);

pub fn request(ctx: &egui::Context, action: Action) {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Vec<Action>>(egui::Id::new("menu-actions"))
            .push(action)
    });
    ctx.request_repaint();
}

pub fn take_actions(ctx: &egui::Context) -> Vec<Action> {
    ctx.data_mut(|data| {
        data.remove_temp(egui::Id::new("menu-actions"))
            .unwrap_or_default()
    })
}

fn item(ctx: &egui::Context, title: &str, key: &str, action: Action) -> Retained<NSMenuItem> {
    let mtm = MainThreadMarker::new().expect("menus run on the main thread");
    let target = EftipiMenuTarget::alloc(mtm).set_ivars((ctx.clone(), action));
    // SAFETY: NSObject initializes the allocated receiver. The selector takes
    // one sender and returns void. representedObject retains the weak target.
    unsafe {
        let target: Retained<EftipiMenuTarget> = msg_send![super(target), init];
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(sel!(performEftipiAction:)),
            &NSString::from_str(key),
        );
        if !key.is_empty() && objc2::available!(macos = 12.0) {
            item.setAllowsAutomaticKeyEquivalentLocalization(false);
        }
        item.setRepresentedObject(Some(&target));
        item.setTarget(Some(&target));
        item
    }
}

fn submenu(parent: &NSMenu, title: &str) -> Retained<NSMenu> {
    let mtm = parent.mtm();
    let title = NSString::from_str(title);
    let entry = NSMenuItem::new(mtm);
    entry.setTitle(&title);
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
    menu.setAutoenablesItems(false);
    entry.setSubmenu(Some(&menu));
    parent.addItem(&entry);
    menu
}

pub struct Menus {
    file: Retained<NSMenu>,
    transfer: Retained<NSMenu>,
    bookmarks: Retained<NSMenu>,
    view: Retained<NSMenu>,
    previous: Option<State>,
}

pub fn install(ctx: &egui::Context) -> Option<Menus> {
    let mtm = MainThreadMarker::new()?;
    let bar = NSApplication::sharedApplication(mtm).mainMenu()?;
    let app = bar.itemAtIndex(0)?.submenu()?;
    // Keep winit's application menu and route Quit through cancellable close.
    for index in 0..app.numberOfItems() {
        if let Some(quit) = app.itemAtIndex(index)
            && quit.action() == Some(sel!(terminate:))
        {
            let replacement = item(ctx, &quit.title().to_string(), "q", Action::Quit);
            app.removeItemAtIndex(index);
            app.insertItem_atIndex(&replacement, index);
            break;
        }
    }
    app.insertItem_atIndex(&item(ctx, "Settings…", ",", Action::Settings), 2);
    app.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), 3);
    Some(Menus {
        file: submenu(&bar, "File"),
        transfer: submenu(&bar, "Transfer"),
        bookmarks: submenu(&bar, "Bookmarks"),
        view: submenu(&bar, "View"),
        previous: None,
    })
}

impl Menus {
    pub fn update(&mut self, ctx: &egui::Context, state: State) {
        use Action::*;
        if self.previous.as_ref() == Some(&state) {
            return;
        }
        let mtm = self.file.mtm();
        let available = !state.blocked && !state.settings;
        let add = |menu: &NSMenu, title: &str, key: &str, action: Action| {
            let enabled = match action {
                CloseSettings => !state.blocked,
                Reconnect => available && state.reconnect,
                Disconnect => available && state.connected,
                CancelAll => available && state.cancellable,
                Find | Refresh => available && !state.typing,
                _ => available,
            };
            let checked = match action {
                Policy(p) => state.policy == p,
                MessageLog => state.log,
                Compare => state.compare,
                Sync => state.sync,
                _ => false,
            };
            let entry = item(ctx, title, key, action);
            entry.setEnabled(enabled);
            entry.setState(checked.into());
            menu.addItem(&entry);
        };
        let separator = |menu: &NSMenu| menu.addItem(&NSMenuItem::separatorItem(mtm));
        let file = &self.file;
        file.removeAllItems();
        add(file, "Site Manager…", "", SiteManager);
        let import = submenu(file, "Import sites");
        add(&import, "Import from eFTiPi file…", "", ImportEftipi);
        separator(&import);
        add(&import, "From FileZilla", "", ImportFileZilla);
        add(&import, "From a FileZilla file…", "", ChooseFileZilla);
        add(&import, "From ~/.ssh/config", "", ImportSsh);
        add(file, "Export sites…", "", ExportSites);
        add(file, "New tab", "t", NewTab);
        if state.settings {
            add(file, "Close Settings", "w", CloseSettings);
        } else {
            add(file, "Close tab", "w", CloseTab);
        }
        separator(file);
        add(file, "Reconnect", "", Reconnect);
        add(file, "Disconnect", "", Disconnect);
        if !state.edits.is_empty() {
            let edits = submenu(file, "Stop editing");
            for path in &state.edits {
                add(
                    &edits,
                    eftipi_remote::path::file_name(path),
                    "",
                    StopEditing(path.clone()),
                );
            }
        }

        let transfer = &self.transfer;
        transfer.removeAllItems();
        let policy = submenu(transfer, "If the target file exists");
        for option in Exists::ALL {
            add(&policy, option.label(), "", Policy(option));
        }
        separator(transfer);
        add(transfer, "Cancel all transfers", "", CancelAll);
        add(transfer, "Clear finished transfers", "", ClearFinished);
        add(transfer, "Retry failed transfers", "", RetryFailed);

        let bookmarks = &self.bookmarks;
        bookmarks.removeAllItems();
        add(bookmarks, "Add bookmark…", "", AddBookmark);
        if !state.bookmarks.is_empty() {
            separator(bookmarks);
            for (index, name) in &state.bookmarks {
                add(bookmarks, name, "", GoTo(*index));
            }
            separator(bookmarks);
            let remove = submenu(bookmarks, "Remove a bookmark");
            for (index, name) in &state.bookmarks {
                add(&remove, name, "", Remove(*index));
            }
        }

        let view = &self.view;
        view.removeAllItems();
        add(view, "Message log", "", MessageLog);
        add(view, "Equalize pane widths", "", Equalize);
        separator(view);
        add(view, "Find files…", "f", Find);
        add(view, "Directory comparison", "", Compare);
        add(view, "Synchronized browsing", "", Sync);
        separator(view);
        add(view, "Refresh both sides", "r", Refresh);
        self.previous = Some(state);
    }
}
