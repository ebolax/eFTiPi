//! Master and export password prompts. Only the local vault key survives unlock.
use super::{App, Then, theme};
use crate::secrets::{Key, SiteArchive};
use egui::{Context, Ui};
use std::path::PathBuf;
use std::sync::mpsc;
use zeroize::Zeroizing;

enum Action {
    Unlock(Then),
    Export(PathBuf),
    Import(SiteArchive),
    Set,
    Disable,
}

pub(super) struct Prompt {
    action: Action,
    password: Zeroizing<String>,
    confirm: Zeroizing<String>,
    error: Option<String>,
    worker: Option<mpsc::Receiver<Result<Key, String>>>,
    focus: bool,
}

impl Prompt {
    fn new(action: Action) -> Self {
        Self {
            action,
            password: Zeroizing::default(),
            confirm: Zeroizing::default(),
            error: None,
            worker: None,
            focus: true,
        }
    }

    fn show(&mut self, ctx: &Context, enabled: bool) -> (bool, bool) {
        let (title, button) = match self.action {
            Action::Export(_) => ("Export sites", "Export"),
            Action::Import(_) => ("Import sites", "Import"),
            Action::Unlock(_) => ("Enter master password", "Unlock"),
            Action::Set if enabled => ("Change master password", "Change"),
            Action::Set => ("Set master password", "Enable"),
            Action::Disable => ("Disable master password?", "Disable"),
        };
        let mut submit = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::new("master-password")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading(title);
            ui.add_space(6.0);
            if self.worker.is_some() {
                ui.spinner();
                return;
            }
            if matches!(self.action, Action::Disable) {
                ui.label("Anyone with the app and sites.toml could recover your saved passwords.");
            } else {
                let setting = matches!(self.action, Action::Set | Action::Export(_));
                let archive = matches!(self.action, Action::Export(_) | Action::Import(_));
                if matches!(self.action, Action::Export(_)) {
                    ui.label("Choose a password to encrypt all sites and saved passwords. You will need it to import this file.");
                } else if archive {
                    ui.label("Enter the password used to export this file. Existing sites will be kept.");
                } else if setting {
                    ui.label(
                        "Use a unique passphrase. Forgotten master passwords cannot be recovered.",
                    );
                } else {
                    ui.label("Saved passwords will stay unlocked until you quit eFTiPi.");
                }
                ui.add_space(6.0);
                let password_field = |ui: &mut Ui, text: &mut String, hint: &str| {
                    let mut field = egui::TextEdit::singleline(text)
                        .password(true)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY)
                        .show(ui);
                    // Do not keep the passphrase in egui's undo history.
                    field.state.clear_undoer();
                    field.response
                };
                let (hint, confirm) = if archive {
                    ("Export password", "Confirm export password")
                } else {
                    ("Master password", "Confirm master password")
                };
                let field = password_field(ui, &mut self.password, hint);
                if self.focus {
                    field.request_focus();
                    self.focus = false;
                }
                if setting {
                    password_field(ui, &mut self.confirm, confirm);
                }
                submit = ui.input(|i| i.key_pressed(egui::Key::Enter));
            }
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                submit |= ui.add(theme::primary_button(button)).clicked();
                cancel = ui.add(theme::secondary_button("Cancel")).clicked();
            });
        });
        (submit, cancel || modal.should_close())
    }
}

impl App {
    pub(super) fn ask_master(&mut self, then: impl FnOnce(&mut App) + 'static) {
        self.master = Some(Prompt::new(Action::Unlock(Box::new(then))));
    }

    pub(super) fn prompt_export(&mut self, path: PathBuf) {
        self.master = Some(Prompt::new(Action::Export(path)));
    }

    pub(super) fn prompt_import(&mut self, archive: SiteArchive) {
        self.master = Some(Prompt::new(Action::Import(archive)));
    }

    fn edit_master(&mut self, action: Action) {
        if self.vault.locked() {
            self.ask_master(move |app| app.master = Some(Prompt::new(action)));
        } else {
            self.master = Some(Prompt::new(action));
        }
    }

    pub(super) fn security_settings(&mut self, ui: &mut Ui) {
        ui.strong("Security");
        let enabled = self.vault.salt().is_some();
        let mut checked = enabled;
        if ui
            .checkbox(&mut checked, "Enable master password")
            .changed()
        {
            self.edit_master(if checked {
                Action::Set
            } else {
                Action::Disable
            });
        }
        if enabled {
            ui.weak("Unlock once per session.");
            if ui.button("Change master password…").clicked() {
                self.edit_master(Action::Set);
            }
        } else {
            ui.weak("The built-in key only hides passwords. Anyone with the app and sites.toml can recover them.");
        }
    }

    fn rekey(&mut self, key: Key) -> Result<(), String> {
        let passwords = self.vault.read(&self.sites)?;
        self.vault
            .save(self.paths.as_ref(), &self.sites, &passwords, Some(key))
    }

    pub(super) fn master_ui(&mut self, ctx: &Context) {
        let Some(mut prompt) = self.master.take() else {
            return;
        };
        let (submit, cancel) = prompt.show(ctx, self.vault.salt().is_some());
        if cancel {
            return;
        }
        if submit {
            if matches!(prompt.action, Action::Disable) {
                match self.rekey(Key::embedded()) {
                    Ok(()) => return,
                    Err(error) => prompt.error = Some(error),
                }
            } else if prompt.password.trim().is_empty() {
                prompt.error = Some("Enter a password.".into());
            } else if matches!(prompt.action, Action::Set | Action::Export(_))
                && prompt.password != prompt.confirm
            {
                prompt.error = Some("Passwords do not match.".into());
            } else {
                let password = std::mem::take(&mut prompt.password);
                prompt.confirm = Zeroizing::default();
                let salt = match prompt.action {
                    Action::Unlock(_) => self.vault.salt(),
                    Action::Import(ref archive) => Some(archive.salt()),
                    _ => None,
                };
                let (tx, rx) = mpsc::channel();
                prompt.worker = Some(rx);
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(Key::derive(&password, salt));
                    ctx.request_repaint();
                });
            }
        }
        if let Some(rx) = &prompt.worker {
            let result = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    self.master = Some(prompt);
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => Err("Password operation failed.".into()),
                Ok(result) => result,
            };
            match result.and_then(|key| match &prompt.action {
                Action::Export(path) => {
                    let passwords = self.vault.read(&self.sites)?;
                    SiteArchive::write(path, &self.sites, &passwords, &key)?;
                    self.dialog = Some(super::Dialog::Message(format!(
                        "Exported {} sites.",
                        self.sites.len()
                    )));
                    Ok(())
                }
                Action::Import(archive) => {
                    let (sites, passwords) = archive.open(&key)?;
                    self.merge_archive(sites, passwords)
                }
                Action::Unlock(_) => self.vault.unlock(&self.sites, key),
                Action::Set => self.rekey(key),
                Action::Disable => unreachable!(),
            }) {
                Ok(()) => {
                    if let Action::Unlock(then) = prompt.action {
                        then(self);
                    }
                    ctx.request_repaint();
                    return;
                }
                Err(error) => {
                    prompt.error = Some(error);
                    prompt.worker = None;
                    prompt.focus = true;
                }
            }
        }
        self.master = Some(prompt);
    }
}
