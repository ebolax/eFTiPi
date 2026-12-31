//! View/Edit, as FileZilla's: a remote file is downloaded to a directory
//! of its own, opened in the configured editor, and watched; when it's
//! saved, eFTiPi offers to upload it back.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eftipi_remote::path;

use super::{App, Dialog, LogKind, Side};
use crate::transfers::{Direction, Exists, NewItem, State};

/// A remote file being edited here.
pub(super) struct Edited {
    pub remote: String,
    pub local: PathBuf,
    transfer: Option<u64>,
    /// A fresh path keeps an editor's old buffer separate until download succeeds.
    refresh: Option<(PathBuf, Option<SystemTime>)>,
    /// When the file was last downloaded or uploaded, as the disk has it.
    synced: Option<SystemTime>,
    /// A change seen once: asked about when it stays (the editor is done
    /// writing).
    pending: Option<SystemTime>,
    /// The user was asked and hasn't answered.
    asking: bool,
}

/// Where edited files go: a directory each, so names don't clash.
fn edit_dir() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir()
        .join("eftipi-edit")
        .join(format!("{}-{nanos:x}", std::process::id()))
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Tests inspect the actual open arguments without launching an application.
#[cfg(test)]
pub(super) static OPENED: std::sync::Mutex<Vec<std::process::Command>> =
    std::sync::Mutex::new(Vec::new());

impl App {
    pub(super) fn editor_settings(&mut self, ui: &mut egui::Ui) {
        ui.strong("Remote file editor");
        let editor = &mut self.settings.remote_editor;
        ui.horizontal(|ui| {
            let name = editor
                .as_deref()
                .and_then(Path::file_stem)
                .map(|s| s.to_string_lossy())
                .unwrap_or("TextEdit (default)".into());
            let label = ui.add_sized([140.0, 22.0], egui::Label::new(name.as_ref()).truncate());
            if let Some(path) = editor.as_ref() {
                label.on_hover_text(path.display().to_string());
            }
            if ui.button("Choose…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title("Choose a remote file editor")
                    .set_directory("/Applications")
                    .add_filter("Applications", &["app"])
                    .pick_file()
            {
                *editor = Some(path);
            }
            if ui
                .add_enabled(editor.is_some(), egui::Button::new("Reset"))
                .on_hover_text("Use TextEdit")
                .clicked()
            {
                *editor = None;
            }
        });
    }

    pub(super) fn open_file(&mut self, path: &Path, side: Side) {
        let mut command = std::process::Command::new("/usr/bin/open");
        if side == Side::Remote {
            match &self.settings.remote_editor {
                Some(editor) => {
                    command.arg("-a").arg(editor);
                }
                None => {
                    command.arg("-e");
                }
            }
        }
        command.arg(path);
        #[cfg(test)]
        OPENED.lock().unwrap().push(command);
        #[cfg(not(test))]
        {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            match command.spawn() {
                Ok(child) => {
                    self.opening.push((child, name.into_owned()));
                    self.ctx.request_repaint();
                }
                Err(e) => self.log(LogKind::Error, format!("Opening {name}: {e}")),
            }
        }
    }

    // Wait for Launch Services to accept the request without blocking the UI.
    pub(super) fn poll_open_files(&mut self) {
        let mut errors = Vec::new();
        self.opening.retain_mut(|(child, name)| {
            match child.try_wait() {
                Ok(None) => return true,
                Ok(Some(status)) if status.success() => {}
                Ok(Some(_)) => errors.push(format!(
                    "Could not open {name}. Check that the application is installed."
                )),
                Err(e) => errors.push(format!("Opening {name}: {e}")),
            }
            false
        });
        for error in errors {
            self.log(LogKind::Error, error);
        }
        if !self.opening.is_empty() {
            self.ctx
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Downloads the remote file `name` of the shown directory and opens
    /// it once it's here.
    pub(super) fn edit(&mut self, name: &str) {
        let remote = path::join(&self.tab.remote.path, name);
        if let Some(edited) = self.tab.edits.iter().find(|e| e.remote == remote) {
            if edited.transfer.is_some() {
                self.dialog = Some(Dialog::Message(format!(
                    "A transfer is in progress for {remote}. Try again when it finishes."
                )));
            } else {
                self.dialog = Some(Dialog::ReopenEdit {
                    remote,
                    download: false,
                });
            }
            return;
        }
        self.download_edit(&remote, None);
    }

    pub(super) fn reopen_edit(&mut self, remote: &str, download: bool) {
        let Some(index) = self.tab.edits.iter().position(|e| e.remote == remote) else {
            return;
        };
        if download {
            self.download_edit(remote, Some(index));
        } else {
            let local = self.tab.edits[index].local.clone();
            self.open_file(&local, Side::Remote);
        }
    }

    fn download_edit(&mut self, remote: &str, refresh: Option<usize>) {
        let Some(server) = self.server() else {
            self.log(
                LogKind::Error,
                format!("Not connected: could not download {remote}"),
            );
            return;
        };
        let name = path::file_name(remote);
        let local = edit_dir().join(name);
        let size = self.tab.remote.row(name).map_or(0, |r| r.size);
        let previous = refresh.map(|i| (i, modified(&self.tab.edits[i].local)));
        let ids = self.tab.transfers.add_with(
            &server,
            vec![NewItem {
                direction: Direction::Download,
                local: local.clone(),
                remote: remote.to_owned(),
                is_dir: false,
                size,
            }],
            Some(Exists::Overwrite),
        );
        self.log(
            LogKind::Status,
            format!("Opening {remote} to view or edit it"),
        );
        let transfer = ids.first().copied();
        if let Some((index, original)) = previous {
            let edited = &mut self.tab.edits[index];
            edited.refresh = Some((local, original));
            edited.transfer = transfer;
            return;
        }
        self.tab.edits.push(Edited {
            remote: remote.to_owned(),
            local,
            transfer,
            refresh: None,
            synced: None,
            pending: None,
            asking: false,
        });
    }

    /// Follows the shown tab's edited files: opens the downloaded ones,
    /// and asks about the ones saved since.
    pub(super) fn poll_edits(&mut self) {
        let mut log = Vec::new();
        let mut ask = None;
        let mut downloaded = Vec::new();
        let transfers = &self.tab.transfers;
        self.tab.edits.retain_mut(|edited| {
            if let Some(id) = edited.transfer {
                match transfers.state_of(id) {
                    Some(State::Done) => {
                        edited.transfer = None;
                        let open = edited.synced.is_none() || edited.refresh.is_some();
                        if let Some((fresh, original)) = edited.refresh.take() {
                            if modified(&edited.local) != original || modified(&fresh).is_none() {
                                log.push((
                                    LogKind::Error,
                                    format!(
                                        "Could not replace {} safely. Kept the local copy.",
                                        edited.remote
                                    ),
                                ));
                                let _ = std::fs::remove_file(fresh);
                                return true;
                            }
                            let old = std::mem::replace(&mut edited.local, fresh);
                            let _ = std::fs::remove_file(old);
                            edited.asking = false;
                        }
                        edited.synced = modified(&edited.local);
                        edited.pending = None;
                        if open {
                            downloaded.push(edited.local.clone());
                        }
                    }
                    Some(state) if !state.finished() => {}
                    state => {
                        if let Some(State::Failed(error)) = state {
                            log.push((LogKind::Error, format!("{}: {error}", edited.remote)));
                        }
                        edited.transfer = None;
                        if let Some((fresh, _)) = edited.refresh.take() {
                            let _ = std::fs::remove_file(fresh);
                        }
                        return edited.synced.is_some();
                    }
                }
                return true;
            }
            if edited.asking || edited.synced.is_none() {
                return true;
            }
            let now = modified(&edited.local);
            if now.is_none() {
                // Deleted (or moved away): nothing to upload any more.
                return false;
            }
            if now != edited.synced {
                if edited.pending == now && ask.is_none() {
                    edited.asking = true;
                    ask = Some(edited.remote.clone());
                } else {
                    edited.pending = now;
                }
            }
            true
        });
        for file in downloaded {
            self.open_file(&file, Side::Remote);
        }
        for (kind, text) in log {
            self.log(kind, text);
        }
        if let Some(remote) = ask {
            self.dialog = Some(Dialog::EditChanged { remote });
        }
    }

    /// The user's answer about a changed file: upload it, or not (`keep`
    /// false stops editing it).
    pub(super) fn edit_changed(&mut self, remote: &str, upload: bool, keep: bool) {
        let server = self.server();
        let Some(index) = self.tab.edits.iter().position(|e| e.remote == remote) else {
            return;
        };
        let edited = &mut self.tab.edits[index];
        edited.asking = false;
        edited.synced = modified(&edited.local);
        edited.pending = None;
        if upload {
            match server {
                Some(server) => {
                    let size = std::fs::metadata(&edited.local).map_or(0, |m| m.len());
                    let ids = self.tab.transfers.add_with(
                        &server,
                        vec![NewItem {
                            direction: Direction::Upload,
                            local: edited.local.clone(),
                            remote: edited.remote.clone(),
                            is_dir: false,
                            size,
                        }],
                        Some(Exists::Overwrite),
                    );
                    edited.transfer = ids.first().copied();
                }
                None => {
                    self.log(
                        LogKind::Error,
                        format!("Not connected: {remote} wasn't uploaded"),
                    );
                }
            }
        }
        if !keep {
            self.stop_editing(remote);
        }
    }

    /// Forgets an edited file, and removes its copy unless it's still to
    /// be uploaded.
    pub(super) fn stop_editing(&mut self, remote: &str) {
        let Some(index) = self.tab.edits.iter().position(|e| e.remote == remote) else {
            return;
        };
        if self.tab.edits[index].transfer.is_some() {
            // The upload runs; the copy goes with the app's exit.
            self.tab.edits.remove(index);
            return;
        }
        let edited = self.tab.edits.remove(index);
        if let Some(dir) = edited.local.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Removes the copies of edited files left by this run.
pub fn clean_up() {
    let mine = format!("{}-", std::process::id());
    let root = std::env::temp_dir().join("eftipi-edit");
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(&mine) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}
