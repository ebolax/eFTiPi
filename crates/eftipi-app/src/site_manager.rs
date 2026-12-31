//! The Site Manager: saved servers, how to log in to them, and where to
//! start. New sites are saved after the first edit, even without a host.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use egui::{RichText, Ui};

use eftipi_remote::{FtpEncryption, Protocol};

use crate::config::{DavPreset, Logon, Site};
use crate::icons::{self, Icon};
use crate::secrets::Passwords;
use crate::theme;
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Save,
    ShowSecret,
    CopySecret,
    Connect(usize),
    Close,
    Quit,
}

#[derive(Clone, Default)]
struct SecretEdit {
    // A duplicate can reference the original until the vault is unlocked.
    source: Option<String>,
    value: Zeroizing<String>,
    changed: bool,
}

// The read-only preview never becomes a pending password edit.
#[derive(Default)]
struct SecretPreview {
    shown: Option<(String, Zeroizing<String>)>,
    request: Option<Outcome>,
}

impl SecretEdit {
    fn ui(
        &mut self,
        ui: &mut Ui,
        id: &str,
        hint: &str,
        label: &str,
        preview: &mut SecretPreview,
    ) -> bool {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let pending = self.source.is_some() && self.value.is_empty();
            let visible = preview.shown.is_some();
            let mut revealed;
            let mut field = if let Some((_, value)) = &preview.shown {
                revealed = value.as_str();
                egui::TextEdit::singleline(&mut revealed).id_salt(("preview", id))
            } else {
                egui::TextEdit::singleline(&mut *self.value)
                    .id_salt(id)
                    .password(true)
                    .hint_text(if pending {
                        "Unchanged unless edited"
                    } else {
                        hint
                    })
            }
            .desired_width(190.0)
            .show(ui);
            field.state.clear_undoer();
            let button = |ui: &mut Ui, icon, action: &str| {
                let text = format!("{action} {label}");
                let response = ui
                    .add_enabled_ui(pending, |ui| icons::icon_button(ui, icon, &text))
                    .inner;
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), &text)
                });
                response.clicked()
            };
            if visible {
                if button(ui, Icon::EyeOff, "Hide") {
                    preview.shown = None;
                }
            } else if button(ui, Icon::Eye, "Show") {
                preview.request = Some(Outcome::ShowSecret);
            }
            if button(ui, Icon::Copy, "Copy") {
                preview.request = Some(Outcome::CopySecret);
            }
            let clear = pending && ui.button("Clear saved password").clicked();
            if clear || (!visible && field.response.changed()) {
                preview.shown = None;
                self.changed = true;
                if self.value.is_empty() {
                    self.source = None;
                }
                return true;
            }
            false
        })
        .inner
    }
}

pub struct SiteManager {
    pub sites: Vec<Site>,
    selected: Option<usize>,
    secrets: HashMap<String, SecretEdit>,
    preview: SecretPreview,
    pub sources_checked: bool,
    /// Whether a key file is a security key's, by path.
    key_kinds: HashMap<String, KeyKind>,
    pub error: Option<String>,
    drafts: std::collections::HashSet<String>,
    delete: Option<usize>,
    editing: Option<egui::Id>,
    saved: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyKind {
    SecurityKey,
    Encrypted,
    Plain,
    Unreadable,
}

impl SiteManager {
    pub fn new(sites: Vec<Site>, select: Option<&str>) -> Self {
        let selected = select
            .and_then(|id| sites.iter().position(|s| s.id == id))
            .or((!sites.is_empty()).then_some(0));
        let key_kinds = sites
            .iter()
            .filter(|s| s.logon == Logon::KeyFile)
            .map(|s| (s.key_file.clone(), key_kind(&expand_home(&s.key_file))))
            .collect();
        let secrets = sites
            .iter()
            .map(|site| {
                (
                    site.id.clone(),
                    SecretEdit {
                        source: Some(site.id.clone()),
                        ..Default::default()
                    },
                )
            })
            .collect();
        Self {
            sites,
            selected,
            secrets,
            preview: SecretPreview::default(),
            sources_checked: false,
            key_kinds,
            error: None,
            drafts: Default::default(),
            delete: None,
            editing: None,
            saved: false,
        }
    }

    pub fn ready_sites(&self) -> impl Iterator<Item = &Site> {
        self.sites.iter().filter(|s| !self.drafts.contains(&s.id))
    }

    pub fn unchanged(&self, sites: &[Site]) -> bool {
        self.ready_sites().eq(sites)
            && self
                .ready_sites()
                .all(|site| !self.secrets.get(&site.id).is_some_and(|edit| edit.changed))
    }

    pub fn check_sources(&mut self, saved: &Passwords) {
        for edit in self.secrets.values_mut() {
            if let Some(id) = &edit.source
                && saved.get(id).is_none_or(|v| v.is_empty())
            {
                edit.source = None;
            }
        }
        self.sources_checked = true;
    }

    pub fn access_secret(&mut self, action: Outcome, mut saved: Passwords, ctx: &egui::Context) {
        self.check_sources(&saved);
        let Some(site) = self.selected.and_then(|i| self.sites.get(i)) else {
            return;
        };
        let Some(value) = self
            .secrets
            .get(&site.id)
            .and_then(|edit| edit.source.as_ref())
            .and_then(|id| saved.remove(id))
        else {
            return;
        };
        if action == Outcome::CopySecret {
            ctx.copy_text(value.to_string());
        } else {
            self.preview.shown = Some((site.id.clone(), value));
        }
    }

    pub fn committed(&mut self, sites: &[Site], saved: &Passwords) {
        for site in sites {
            let edit = self.secrets.entry(site.id.clone()).or_default();
            edit.source = saved.contains_key(&site.id).then(|| site.id.clone());
            edit.value = Zeroizing::default();
            edit.changed = false;
        }
        self.saved = true;
        self.error = None;
        self.editing = None;
    }

    pub fn add_imports(&mut self, sites: &[Site]) {
        self.sources_checked = false;
        for site in sites {
            self.secrets.insert(
                site.id.clone(),
                SecretEdit {
                    source: Some(site.id.clone()),
                    ..Default::default()
                },
            );
        }
        self.sites.extend_from_slice(sites);
    }

    pub fn passwords(&self, saved: &Passwords) -> Passwords {
        let mut passwords = Passwords::new();
        for site in self.ready_sites() {
            let Some(edit) = self.secrets.get(&site.id) else {
                continue;
            };
            if !edit.value.is_empty() && matches!(site.logon, Logon::Normal | Logon::KeyFile) {
                passwords.insert(site.id.clone(), edit.value.clone());
            } else if let Some(value) = edit.source.as_ref().and_then(|id| saved.get(id)) {
                passwords.insert(site.id.clone(), value.clone());
            }
        }
        passwords
    }

    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        if !ctx.input(|i| i.focused) {
            self.preview.shown = None;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.editing = None;
            return Some(Outcome::Quit);
        }
        let mut outcome = None;
        let mut open = true;
        let previous = self.selected;
        let count = self.sites.len();
        egui::Window::new("Site Manager")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([872.0, 470.0])
            .show(ctx, |ui| {
                outcome = self.contents(ui);
            });
        if let Some(index) = self.delete {
            let mut cancel = false;
            let modal = egui::Modal::new("delete-site".into()).show(ctx, |ui| {
                ui.set_width(340.0);
                ui.heading("Delete site?");
                ui.label(format!(
                    "Delete “{}” and its saved password?",
                    self.sites[index].name
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(theme::danger_button("Delete site")).clicked() {
                        let site = self.sites.remove(index);
                        self.secrets.remove(&site.id);
                        self.drafts.remove(&site.id);
                        self.selected = self.sites.len().checked_sub(1).map(|last| index.min(last));
                        self.delete = None;
                        outcome = Some(Outcome::Save);
                    }
                    cancel = ui.add(theme::secondary_button("Cancel")).clicked();
                });
            });
            if cancel || modal.should_close() {
                self.delete = None;
            }
            if self.delete.is_some() {
                return None;
            }
        } else if !open
            || (!egui::Popup::is_any_open(ctx)
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)))
        {
            outcome = Some(Outcome::Close);
        }
        if self.selected != previous || self.sites.len() != count {
            self.preview.shown = None;
            outcome.get_or_insert(Outcome::Save);
        }
        if let Some(id) = self.editing
            && !ctx.memory(|m| m.has_focus(id))
        {
            outcome.get_or_insert(Outcome::Save);
        }
        if outcome.is_some() {
            self.editing = None;
        }
        outcome
    }

    fn contents(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let mut connect = None;
        let mut delete = None;
        let has_host = |site: &Site| !site.host.trim().is_empty();
        let mut outcome = None;
        egui::Panel::bottom("site-manager-buttons")
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_connect = self
                        .selected
                        .and_then(|i| self.sites.get(i))
                        .is_some_and(has_host);
                    if ui.add(theme::secondary_button("Close")).clicked() {
                        outcome = Some(Outcome::Close);
                    }
                    if ui
                        .add_enabled(can_connect, theme::primary_button("Connect"))
                        .clicked()
                    {
                        connect = self.selected;
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let size = egui::TextStyle::Body.resolve(ui.style()).size - 2.0;
                        if let Some(error) = &self.error {
                            ui.colored_label(
                                ui.visuals().error_fg_color,
                                RichText::new("Save failed").size(size),
                            )
                            .on_hover_text(error);
                            if ui.button("Retry").clicked() {
                                outcome = Some(Outcome::Save);
                            }
                        } else if self.editing.is_some() {
                            ui.label(RichText::new("Unsaved changes").size(size).weak());
                        } else if self.saved {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.add(
                                Icon::Success
                                    .mono(ui.visuals().weak_text_color())
                                    .fit_to_exact_size(egui::Vec2::splat(size)),
                            );
                            ui.label(RichText::new("Saved").size(size).weak());
                        }
                    });
                });
            });
        // Window resizing measures minimum content in a narrow sizing pass.
        // Keep that measurement separate from the saved divider position.
        let list_id = if ui.is_sizing_pass() {
            "site-manager-list-measure"
        } else {
            "site-manager-list"
        };
        egui::Panel::left(list_id)
            .resizable(true)
            .default_size(264.0)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            }))
            .show(ui, |ui| {
                // ScrollArea persists its offset across launches. This marker only
                // lives in the current app session, even when the window closes.
                let seen = egui::Id::new("site-manager-list-seen");
                let mut scroll_to_top =
                    !ui.is_sizing_pass() && ui.data(|data| data.get_temp::<()>(seen).is_none());
                if scroll_to_top {
                    ui.data_mut(|data| data.insert_temp(seen, ()));
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if icons::icon_text_button(ui, Icon::Plus, "New site").clicked() {
                        let site = Site::default();
                        self.drafts.insert(site.id.clone());
                        self.sites.insert(0, site);
                        self.selected = Some(0);
                        scroll_to_top = true;
                    }
                    let any = self.selected.is_some();
                    if ui
                        .add_enabled_ui(any, |ui| {
                            icons::icon_button(ui, Icon::Copy, "Duplicate the site")
                        })
                        .inner
                        .clicked()
                        && let Some(i) = self.selected
                    {
                        let mut copy = self.sites[i].clone();
                        let edit = self.secrets.get(&copy.id).cloned().unwrap_or_default();
                        copy.id = crate::config::new_id();
                        copy.name = format!("Copy of {}", copy.name);
                        self.secrets.insert(copy.id.clone(), edit);
                        self.sites.insert(i + 1, copy);
                        self.selected = Some(i + 1);
                    }
                    if ui
                        .add_enabled_ui(any, |ui| {
                            icons::icon_button(ui, Icon::Trash, "Delete the site")
                        })
                        .inner
                        .clicked()
                        && let Some(i) = self.selected
                    {
                        delete = Some(i);
                    }
                });
                ui.separator();
                let mut list = egui::ScrollArea::vertical();
                if scroll_to_top {
                    list = list.vertical_scroll_offset(0.0);
                }
                list.show(ui, |ui| {
                    for (i, site) in self.sites.iter().enumerate() {
                        let label = if site.name.trim().is_empty() {
                            "(unnamed)"
                        } else {
                            site.name.as_str()
                        };
                        let icon = match site.logon {
                            Logon::KeyFile
                                if self.key_kinds.get(&site.key_file)
                                    == Some(&KeyKind::SecurityKey) =>
                            {
                                Icon::SecurityKey
                            }
                            Logon::KeyFile => Icon::Key,
                            _ => Icon::Server,
                        };
                        let host = if site.host.is_empty() {
                            "no host"
                        } else {
                            &site.host
                        };
                        let mut font = egui::TextStyle::Button.resolve(ui.style());
                        let mut text = egui::text::LayoutJob::default();
                        let color = egui::Color32::PLACEHOLDER;
                        let bold = egui::FontId::new(font.size, theme::site_name_family());
                        text.append(label, 0.0, egui::TextFormat::simple(bold, color));
                        font.size -= 2.0;
                        text.append(
                            &format!("\n{host}"),
                            0.0,
                            egui::TextFormat::simple(font, color),
                        );
                        let selected = self.selected == Some(i);
                        let button = egui::Button::image_and_text(icon.sized(ui, 20.0), text)
                            .selected(selected)
                            .frame_when_inactive(selected)
                            .min_size(egui::vec2(ui.available_width(), 38.0));
                        let button = if selected {
                            button.fill(ui.visuals().selection.bg_fill.gamma_multiply(0.55))
                        } else {
                            button
                        };
                        let response = ui.add(button);
                        if response.clicked() || response.secondary_clicked() {
                            self.selected = Some(i);
                            if response.double_clicked() && has_host(site) {
                                connect = Some(i);
                            }
                        }
                        response.context_menu(|ui| {
                            ui.set_min_width(130.0);
                            if icons::menu_item(ui, Icon::Connect, "Connect", has_host(site)) {
                                connect = Some(i);
                                ui.close();
                            }
                            ui.separator();
                            if icons::menu_item(ui, Icon::Trash, "Delete", true) {
                                delete = Some(i);
                                ui.close();
                            }
                        });
                    }
                    if self.sites.is_empty() {
                        ui.weak("No sites yet: add one with New site.");
                    }
                });
            });
        if delete.is_some() {
            self.delete = delete;
        }
        egui::CentralPanel::default().show(ui, |ui| {
            let Some(index) = self.selected else {
                ui.weak("Select a site, or add one.");
                return;
            };
            let before = self.sites[index].clone();
            if self.form(ui, index) || before != self.sites[index] {
                self.error = None;
                self.drafts.remove(&before.id);
                // Only text input waits for blur. Buttons and selectors commit immediately.
                self.editing = ui
                    .memory(|m| m.focused())
                    .filter(|id| egui::TextEdit::load_state(ui.ctx(), *id).is_some());
                if self.editing.is_none() {
                    outcome.get_or_insert(Outcome::Save);
                }
                ui.ctx().request_repaint();
            }
        });
        connect
            .map(Outcome::Connect)
            .or(outcome)
            .or(self.preview.request.take())
    }

    fn form(&mut self, ui: &mut Ui, index: usize) -> bool {
        let mut password_changed = false;
        let id = self.sites[index].id.clone();
        if self
            .preview
            .shown
            .as_ref()
            .is_some_and(|(shown, _)| shown != &id)
        {
            self.preview.shown = None;
        }
        let logon = self.sites[index].logon;
        let protocol = self.sites[index].protocol;
        let key_kind = (logon == Logon::KeyFile).then(|| {
            let path = self.sites[index].key_file.clone();
            *self
                .key_kinds
                .entry(path.clone())
                .or_insert_with(|| key_kind(&expand_home(&path)))
        });
        let secret = self.secrets.entry(id.clone()).or_default();
        let site = &mut self.sites[index];
        let user_before = site.user.clone();
        egui::Grid::new("site-form")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label("Name:");
                ui.add(egui::TextEdit::singleline(&mut site.name).desired_width(f32::INFINITY));
                ui.end_row();

                ui.label("Protocol:");
                let before = (site.protocol, site.encryption);
                egui::ComboBox::from_id_salt("protocol")
                    .selected_text(site.protocol.label())
                    .width(300.0)
                    .show_ui(ui, |ui| {
                        for protocol in Protocol::ALL {
                            ui.selectable_value(&mut site.protocol, protocol, protocol.label());
                        }
                    });
                ui.end_row();
                if !site.protocol.encryptions().is_empty() {
                    // HTTP protocols choose between HTTPS and HTTP.
                    if !site.protocol.encryptions().contains(&site.encryption) {
                        site.encryption = site.protocol.encryptions()[0];
                    }
                    ui.label("Encryption:");
                    egui::ComboBox::from_id_salt("encryption")
                        .selected_text(site.encryption.label_for(site.protocol))
                        .width(300.0)
                        .show_ui(ui, |ui| {
                            for &encryption in site.protocol.encryptions() {
                                ui.selectable_value(
                                    &mut site.encryption,
                                    encryption,
                                    encryption.label_for(site.protocol),
                                );
                            }
                        });
                    ui.end_row();
                    if site.encryption == FtpEncryption::Plain {
                        ui.label("");
                        ui.horizontal_wrapped(|ui| {
                            ui.add(Icon::Warning.sized(ui, 14.0));
                            ui.colored_label(
                                ui.visuals().warn_fg_color,
                                "The password and the files travel unencrypted.",
                            );
                        });
                        ui.end_row();
                    }
                }
                if site.protocol == Protocol::WebDav {
                    ui.label("Preset:");
                    let preset = site.preset;
                    egui::ComboBox::from_id_salt("preset")
                        .selected_text(site.preset.label())
                        .width(300.0)
                        .show_ui(ui, |ui| {
                            for preset in DavPreset::ALL {
                                ui.selectable_value(&mut site.preset, preset, preset.label());
                            }
                        });
                    ui.end_row();
                    // Nextcloud and ownCloud: HTTPS, and their folder.
                    if site.preset != preset
                        && let Some(folder) = site.preset.folder(&site.user)
                    {
                        site.encryption = FtpEncryption::Explicit;
                        site.port = 443;
                        site.remote_dir = folder;
                    }
                }
                // The default port follows the protocol, unless one was set.
                if before != (site.protocol, site.encryption) {
                    let old_default = before.0.default_port(before.1);
                    if site.port == old_default || site.port == 0 {
                        site.port = site.protocol.default_port(site.encryption);
                    }
                    if !Logon::of(site.protocol).contains(&site.logon) {
                        site.logon = Logon::Normal;
                    }
                }

                ui.label("Host:");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut site.host)
                            .hint_text("example.com")
                            .desired_width(220.0),
                    );
                    ui.label("Port:");
                    ui.add(egui::DragValue::new(&mut site.port).range(1..=65535));
                });
                ui.end_row();

                if site.protocol == Protocol::Sftp {
                    jump_host_row(ui, &mut site.jump_host);
                }

                ui.label("Logon type:");
                egui::ComboBox::from_id_salt("logon")
                    .selected_text(site.logon.label())
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for &logon in Logon::of(site.protocol) {
                            ui.selectable_value(&mut site.logon, logon, logon.label());
                        }
                    });
                ui.end_row();

                if site.protocol == Protocol::S3 {
                    ui.label("Region:");
                    let hint = if site.logon == Logon::AwsProfile {
                        "the profile's, or us-east-1"
                    } else {
                        "us-east-1"
                    };
                    ui.add(
                        egui::TextEdit::singleline(&mut site.region)
                            .hint_text(hint)
                            .desired_width(220.0),
                    );
                    ui.end_row();
                }

                let s3 = site.protocol == Protocol::S3;
                if !matches!(site.logon, Logon::Anonymous | Logon::AwsProfile) {
                    ui.label(if s3 { "Access key ID:" } else { "User:" });
                    ui.add(egui::TextEdit::singleline(&mut site.user).desired_width(220.0));
                    ui.end_row();
                }

                if logon != site.logon || protocol != site.protocol {
                    self.preview.shown = None;
                }
                match site.logon {
                    Logon::Normal => {
                        ui.label(if s3 { "Secret key:" } else { "Password:" });
                        password_changed = secret.ui(ui, &id, "", if s3 { "secret key" } else { "password" }, &mut self.preview);
                        ui.end_row();
                    }
                    Logon::KeyFile => {
                        ui.label("Key file:");
                        ui.horizontal(|ui| {
                            let edit = ui.add(
                                egui::TextEdit::singleline(&mut site.key_file)
                                    .hint_text("~/.ssh/id_ed25519_sk")
                                    .desired_width(260.0),
                            );
                            if edit.changed() {
                                self.key_kinds.remove(&site.key_file);
                            }
                            if ui.button("Browse...").clicked() {
                                let mut dialog = rfd::FileDialog::new().set_title("Key file");
                                if let Some(ssh) = std::env::home_dir().map(|h| h.join(".ssh"))
                                    && ssh.is_dir()
                                {
                                    dialog = dialog.set_directory(ssh);
                                }
                                if let Some(path) = dialog.pick_file() {
                                    site.key_file = path.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("");
                        match key_kind {
                            Some(KeyKind::SecurityKey) => {
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(Icon::SecurityKey.image(ui));
                                    ui.label(
                                        RichText::new(
                                            "Security key (FIDO / YubiKey): asks for its touch and PIN",
                                        )
                                        .color(ui.visuals().hyperlink_color),
                                    );
                                });
                            }
                            Some(KeyKind::Unreadable) if !site.key_file.is_empty() => {
                                ui.colored_label(
                                    ui.visuals().warn_fg_color,
                                    "Can't read this key file.",
                                );
                            }
                            _ => {
                                ui.weak(
                                    "OpenSSH, PEM or PuTTY key, or the key file of a security \
                                     key (ssh-keygen -t ed25519-sk).",
                                );
                            }
                        }
                        ui.end_row();
                        ui.label("Passphrase:");
                        let hint = if key_kind == Some(KeyKind::Encrypted) {
                            "asked for when empty"
                        } else {
                            "if the key file has one"
                        };
                        password_changed = secret.ui(ui, &id, hint, "passphrase", &mut self.preview);
                        ui.end_row();
                    }
                    Logon::Agent => {
                        ui.label("");
                        ui.weak(
                            "Uses the keys of the SSH agent (ssh-agent); security keys \
                             in it sign there.",
                        );
                        ui.end_row();
                    }
                    Logon::AwsProfile => {
                        ui.label("Profile:");
                        ui.add(
                            egui::TextEdit::singleline(&mut site.aws_profile)
                                .hint_text("default")
                                .desired_width(220.0),
                        );
                        ui.end_row();
                        ui.label("");
                        ui.weak(
                            "The keys, session token and region of this profile in \
                             ~/.aws/credentials and ~/.aws/config; \"env\" takes \
                             AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY and AWS_SESSION_TOKEN.",
                        );
                        ui.end_row();
                    }
                    Logon::AskPassword | Logon::Anonymous => {}
                }

                // Nextcloud's folder follows the user, unless changed.
                if site.protocol == Protocol::WebDav
                    && site.user != user_before
                    && let Some(old) = site.preset.folder(&user_before)
                    && site.remote_dir == old
                    && let Some(folder) = site.preset.folder(&site.user)
                {
                    site.remote_dir = folder;
                }
                let (label, hint) = match site.protocol {
                    Protocol::WebDav => ("WebDAV folder:", "/remote.php/dav/files/USER (Nextcloud)"),
                    Protocol::S3 => ("Remote directory:", "/bucket/folder (empty: all buckets)"),
                    _ => ("Remote directory:", "home directory"),
                };
                ui.label(label);
                ui.add(
                    egui::TextEdit::singleline(&mut site.remote_dir)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY),
                );
                ui.end_row();

                ui.label("Local directory:");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut site.local_dir)
                            .hint_text("unchanged")
                            .desired_width(260.0),
                    );
                    if ui.button("Browse...").clicked()
                        && let Some(dir) = rfd::FileDialog::new().pick_folder()
                    {
                        site.local_dir = dir.display().to_string();
                    }
                });
                ui.end_row();
            });
        password_changed
    }
}

/// The jump host (ProxyJump) of an SFTP site, and what's wrong with it.
fn jump_host_row(ui: &mut Ui, jump_host: &mut String) {
    ui.label("Jump host:");
    ui.add(
        egui::TextEdit::singleline(jump_host)
            .hint_text("none, or [user@]host[:port]")
            .desired_width(220.0),
    );
    ui.end_row();
    match eftipi_remote::Jump::parse(jump_host) {
        Err(problem) => {
            ui.label("");
            ui.colored_label(ui.visuals().warn_fg_color, problem);
            ui.end_row();
        }
        Ok(Some(_)) => {
            ui.label("");
            ui.weak(
                "Connects through it (ssh -J), logging in with the same credentials; the user \
                 is the site's if not given.",
            );
            ui.end_row();
        }
        Ok(None) => {}
    }
}

fn key_kind(path: &Path) -> KeyKind {
    if !path.is_file() {
        KeyKind::Unreadable
    } else if eftipi_remote::is_security_key(path) {
        KeyKind::SecurityKey
    } else if eftipi_remote::is_encrypted_key(path) {
        KeyKind::Encrypted
    } else {
        KeyKind::Plain
    }
}

/// `~/x` as the path under the home directory.
pub fn expand_home(path: &str) -> PathBuf {
    let path = path.trim();
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_edits_preserve_untouched_entries_and_remove_deleted_sites() {
        let site = Site::default();
        let id = site.id.clone();
        let mut manager = SiteManager::new(vec![site], None);
        let saved = Passwords::from([(id.clone(), Zeroizing::new("old".into()))]);
        assert!(manager.passwords(&saved)[&id].as_str() == "old");
        manager.secrets.get_mut(&id).unwrap().value.push_str("new");
        assert!(manager.passwords(&saved)[&id].as_str() == "new");
        manager.secrets.insert(id.clone(), SecretEdit::default());
        assert!(manager.passwords(&saved).is_empty());
        manager.sites.clear();
        assert!(manager.passwords(&saved).is_empty());
    }
}
