//! The main scenes of the UI, driven against the SFTP server in the
//! process. With `EFTIPI_SCREENSHOTS=<dir>` they are rendered (wgpu)
//! and saved as PNGs there; without, they run headless as UI tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eftipi_remote::testserver::{self, FtpTestServer, S3TestServer, TestServer};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

fn out_dir() -> Option<PathBuf> {
    std::env::var_os("EFTIPI_SCREENSHOTS").map(PathBuf::from)
}

/// Rendering takes the GPU: one scene at a time.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn harness(dark: bool) -> Harness<'static, App> {
    harness_with_step(dark, 0.25)
}

fn harness_with_step(dark: bool, seconds: f32) -> Harness<'static, App> {
    let builder = Harness::builder()
        .with_step_dt(seconds)
        .with_size(egui::vec2(1280.0, 800.0))
        .with_pixels_per_point(1.5);
    let builder = if out_dir().is_some() {
        builder.wgpu()
    } else {
        builder
    };
    let harness = builder.build_eframe(|cc| App::new(cc, None));
    harness.ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    harness
}

fn save(harness: &mut Harness<'_, App>, name: &str) {
    harness.run_steps(4);
    let Some(dir) = out_dir() else { return };
    fs::create_dir_all(&dir).unwrap();
    let image = harness.render().expect("render");
    let path = dir.join(format!("{name}.png"));
    image.save(&path).unwrap();
    eprintln!("wrote {}", path.display());
}

/// Steps the UI until `done`, for what worker threads deliver.
fn wait(harness: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(harness.state()) {
        assert!(Instant::now() < deadline, "waiting for {what}");
        harness.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("eftipi-ui-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A local and a served directory with some files.
fn fill(local: &Path, served: &Path) {
    fs::create_dir_all(local.join("photos")).unwrap();
    fs::create_dir_all(local.join("site")).unwrap();
    fs::write(local.join("notes.md"), "# Notes\n").unwrap();
    fs::write(local.join("report-2026.pdf"), vec![0u8; 1_234_567]).unwrap();
    fs::write(local.join("backup.tar.gz"), vec![0u8; 4_800_000]).unwrap();
    fs::write(local.join("site/index.html"), "<h1>hi</h1>").unwrap();
    for dir in ["public_html", "logs", "upload"] {
        fs::create_dir_all(served.join(dir)).unwrap();
    }
    fs::write(served.join(".bashrc"), "export EDITOR=vi\n").unwrap();
    fs::write(served.join("deploy.sh"), "#!/bin/sh\n").unwrap();
    fs::write(served.join("database.sql.gz"), vec![1u8; 2_500_000]).unwrap();
    fs::write(served.join("public_html/index.php"), "<?php").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(served.join("deploy.sh"), fs::Permissions::from_mode(0o755)).unwrap();
}

/// Connects the app to `server`, waiting for the remote listing.
fn connect(harness: &mut Harness<'_, App>, server: &TestServer) {
    let ctx = harness.ctx.clone();
    harness.state_mut().connect(
        &ctx,
        Attempt {
            params: Params::Sftp(server.params()),
            remote_dir: String::new(),
        },
    );
    wait(harness, "the remote listing", |app| {
        app.tab.state == ConnState::Connected && !app.tab.remote.rows.is_empty()
    });
}

#[test]
fn connected_with_transfers() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("main");
    let (local, served) = (dir.join("local"), dir.join("served"));
    fill(&local, &served);
    let server = TestServer::start(&served, &dir.join("known_hosts"));
    let mut harness = harness(true);
    harness.state_mut().list_local(&local);
    harness.state_mut().settings.quick_host = "sftp://test@127.0.0.1".into();
    connect(&mut harness, &server);
    {
        let app = harness.state();
        let names: Vec<&str> = app
            .tab
            .remote
            .rows
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "logs",
                "public_html",
                "upload",
                ".bashrc",
                "database.sql.gz",
                "deploy.sh"
            ]
        );
        let deploy = app.tab.remote.row("deploy.sh").unwrap();
        assert_eq!(format::permissions(deploy), "-rwxr-xr-x");
    }

    // Upload a file and a directory, download one: as the panes do it.
    harness
        .state_mut()
        .remote_action(Action::Open("upload".into()));
    wait(&mut harness, "the upload directory", |app| {
        app.tab.remote.path == "/upload" && !app.tab.remote.busy
    });
    harness.state_mut().local_action(Action::Transfer(vec![
        "report-2026.pdf".into(),
        "site".into(),
    ]));
    wait(&mut harness, "the uploads", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .iter()
            .filter(|i| !i.is_dir && i.state == State::Done)
            .count()
            == 2
    });
    assert_eq!(
        fs::read(served.join("upload/site/index.html")).unwrap(),
        b"<h1>hi</h1>"
    );
    // The remote pane shows what arrived.
    wait(&mut harness, "the refreshed listing", |app| {
        app.tab.remote.row("report-2026.pdf").is_some() && app.tab.remote.row("site").is_some()
    });
    // Queued for a server that isn't connected: they wait.
    harness.state().tab.transfers.add(
        "backup.example.com",
        vec![NewItem {
            direction: Direction::Upload,
            local: local.join("backup.tar.gz"),
            remote: "/srv/backups/backup.tar.gz".into(),
            is_dir: false,
            size: 4_800_000,
        }],
    );
    harness.state_mut().queue_tab = QueueTab::Queued;
    save(&mut harness, "main-dark");
    harness.state_mut().queue_tab = QueueTab::Done;
    harness.ctx.set_theme(egui::Theme::Light);
    save(&mut harness, "main-light");

    // Mkdir, rename and delete on the server, through the dialogs' actions.
    harness.state_mut().mkdir(Side::Remote, "new-dir");
    wait(&mut harness, "the new directory", |app| {
        app.tab.remote.row("new-dir").is_some()
    });
    harness
        .state_mut()
        .rename(Side::Remote, "new-dir", "renamed");
    wait(&mut harness, "the rename", |app| {
        app.tab.remote.row("renamed").is_some()
    });
    harness
        .state_mut()
        .delete(Side::Remote, &["renamed".into(), "site".into()]);
    wait(&mut harness, "the deletes", |app| {
        app.tab.remote.row("renamed").is_none() && app.tab.remote.row("site").is_none()
    });
    assert!(!served.join("upload/site").exists());
    harness
        .state_mut()
        .chmod(&["report-2026.pdf".into()], 0o600);
    wait(&mut harness, "the permissions", |app| {
        app.tab
            .remote
            .row("report-2026.pdf")
            .is_some_and(|r| r.permissions == Some(0o600))
    });

    harness.state_mut().disconnect();
    harness.step();
    assert!(harness.state().tab.remote.rows.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn target_exists_asks() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("exists");
    let (local, served) = (dir.join("local"), dir.join("served"));
    fill(&local, &served);
    fs::write(local.join("database.sql.gz"), vec![1u8; 1_000_000]).unwrap();
    let server = TestServer::start(&served, &dir.join("known_hosts"));
    let mut harness = harness(true);
    harness.state_mut().list_local(&local);
    connect(&mut harness, &server);
    harness
        .state_mut()
        .remote_action(Action::Transfer(vec!["database.sql.gz".into()]));
    wait(&mut harness, "the question", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .iter()
            .any(|i| matches!(i.state, State::Asking(_)))
    });
    harness.state_mut().exists_choice = Exists::Resume;
    save(&mut harness, "exists");
    harness.get_by_label("OK").click();
    wait(&mut harness, "the resumed download", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .iter()
            .any(|i| i.state == State::Done)
    });
    assert_eq!(
        fs::read(local.join("database.sql.gz")).unwrap().len(),
        2_500_000
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unknown_host_key_then_trusted() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("hostkey");
    let served = dir.join("served");
    fs::create_dir_all(served.join("www")).unwrap();
    let server = TestServer::start(&served, &dir.join("trusted_by_server"));
    let mut harness = harness(false);
    let mut params = server.params();
    params.known_hosts = dir.join("known_hosts");
    let ctx = harness.ctx.clone();
    harness.state_mut().connect(
        &ctx,
        Attempt {
            params: Params::Sftp(params),
            remote_dir: String::new(),
        },
    );
    wait(&mut harness, "the host key question", |app| {
        matches!(app.dialog, Some(Dialog::HostKey(..)))
    });
    save(&mut harness, "host-key");
    harness.get_by_label("Trust and connect").click();
    wait(&mut harness, "the listing", |app| {
        app.tab.remote.row("www").is_some()
    });
    assert!(
        fs::read_to_string(dir.join("known_hosts"))
            .unwrap()
            .contains("[127.0.0.1]:")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn security_key_prompts() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("sk");
    let key_file = dir.join("id_ecdsa_sk");
    testserver::write_security_key_file(&key_file);
    assert!(eftipi_remote::is_security_key(&key_file));
    let mut harness = harness(false);
    harness.state_mut().list_local(&dir);
    save(&mut harness, "not-connected");
    harness.ctx.set_theme(egui::Theme::Dark);
    let site = Site {
        name: "Production (YubiKey)".into(),
        host: "web01.example.com".into(),
        user: "deploy".into(),
        logon: Logon::KeyFile,
        key_file: key_file.display().to_string(),
        remote_dir: "/var/www".into(),
        ..Site::default()
    };
    let id = site.id.clone();
    harness.state_mut().sites = vec![
        site,
        Site {
            name: "Backup server".into(),
            host: "backup.example.com".into(),
            user: "backup".into(),
            logon: Logon::Agent,
            ..Site::default()
        },
    ];
    harness.state_mut().open_site_manager(Some(&id));
    save(&mut harness, "site-manager");
    harness.get_by_label("Cancel").click();
    harness.step();
    assert!(harness.state().site_manager.is_none());

    // Waiting for the touch.
    harness.state_mut().tab.state = ConnState::Connecting { touch: true };
    save(&mut harness, "touch");
    harness.get_by_label("Cancel").click();
    harness.step();
    assert!(harness.state().tab.state == ConnState::Idle);

    // The key wants its PIN: asked, then used for the next attempt.
    let attempt = Attempt {
        params: Params::Sftp(SshParams {
            host: "web01.example.com".into(),
            port: 22,
            username: "deploy".into(),
            auth: Auth::KeyFile {
                path: key_file.clone(),
                passphrase: String::new(),
            },
            pin: None,
            known_hosts: dir.join("known_hosts"),
            on_touch: None,
            on_prompt: None,
            jump: None,
        }),
        remote_dir: String::new(),
    };
    harness.state_mut().dialog = Some(Dialog::Secret {
        kind: SecretKind::Pin,
        message: "logging in to web01.example.com: the security key didn't sign: it needs its PIN"
            .into(),
        value: String::new(),
        attempt: Box::new(attempt),
    });
    save(&mut harness, "pin");
    let _ = fs::remove_dir_all(&dir);
}

fn drag(harness: &mut Harness<'_, App>, divider: egui::Pos2, target: egui::Pos2) {
    harness.hover_at(divider);
    harness.drag_at(divider);
    harness.run_steps(2);
    harness.hover_at(target);
    harness.run_steps(2);
    harness.drop_at(target);
    harness.run_steps(3);
}

#[test]
fn site_manager_double_click_connects_clicked_site() {
    let _guard = LOCK.lock().unwrap();
    for dark in [false, true] {
        let mut harness = harness_with_step(dark, 1.0 / 60.0);
        let target = Site {
            name: "Backup".into(),
            host: "backup.example.com".into(),
            logon: Logon::AskPassword,
            ..Site::default()
        };
        let id = target.id.clone();
        harness.state_mut().sites = vec![Site::default(), target];
        harness.state_mut().open_site_manager(None);
        harness.run_steps(15);
        save(
            &mut harness,
            if dark {
                "selection-dark"
            } else {
                "selection-light"
            },
        );

        for _ in 0..2 {
            harness.get_by_label("New site\nno host").click();
            harness.run_steps(4);
        }
        assert!(harness.state().site_manager.is_some());
        harness.run_steps(35);

        let row = "Backup\nbackup.example.com";
        harness.get_by_label(row).click();
        harness.run_steps(4);
        assert!(harness.state().site_manager.is_some());
        assert!(harness.state().tab.site.is_none());
        harness.get_by_label(row).click();
        harness.run_steps(4);
        assert!(harness.state().site_manager.is_none());
        assert_eq!(harness.state().tab.site.as_ref().unwrap().id, id);
        assert!(matches!(
            harness.state().dialog,
            Some(Dialog::Secret { .. })
        ));
    }
}

#[test]
fn site_manager_escape_discards_new_site() {
    let mut harness = harness(true);
    harness.state_mut().sites.clear();
    harness.state_mut().open_site_manager(None);
    harness.run_steps(5);
    harness.get_by_label("New site").click();
    harness.run_steps(3);
    assert!(harness.query_by_label("Protocol:").is_some());

    harness.key_press(egui::Key::Escape);
    harness.run_steps(2);
    assert!(harness.state().site_manager.is_none());
    assert!(harness.state().sites.is_empty());
}

struct SavedMemory(Option<String>);
impl eframe::Storage for SavedMemory {
    fn get_string(&self, _: &str) -> Option<String> {
        self.0.clone()
    }
    fn set_string(&mut self, _: &str, value: String) {
        self.0 = Some(value);
    }
    fn remove_string(&mut self, _: &str) {
        self.0 = None;
    }
    fn flush(&mut self) {}
}

#[test]
fn settings_theme_from_application_menu() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut harness = harness(true);
    harness.run_steps(3);
    harness.get_by_label("View").click();
    harness.run_steps(3);
    assert!(harness.query_by_label("Equalize pane widths").is_some());
    assert!(harness.query_by_label("Follow the system").is_none());
    harness.key_press(egui::Key::Escape);
    harness.run_steps(2);

    crate::native_menu::request_settings(&harness.ctx);
    save(&mut harness, "settings");
    for (label, pref) in [
        ("Light", ThemePref::Light),
        ("Follow the system", ThemePref::System),
        ("Dark", ThemePref::Dark),
    ] {
        harness.get_by_label(label).click();
        harness.run_steps(3);
        assert_eq!(harness.state().settings.theme, pref);
        assert_eq!(harness.ctx.options(|o| o.theme_preference), pref.egui());
    }
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::W);
    harness.run_steps(3);
    assert!(!harness.state().settings_open);
    let mut saved = SavedMemory(None);
    eframe::App::save(harness.state_mut(), &mut saved);
    let restored: Settings = eframe::get_value(&saved, "settings").unwrap();
    assert_eq!(restored.theme, ThemePref::Dark);

    crate::native_menu::request_settings(&harness.ctx);
    harness.run_steps(3);
    assert!(harness.state().settings_open);
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);
    assert!(!harness.state().settings_open);
}

#[test]
fn settings_row_height_updates_both_panes() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut harness = harness(true);
    let dir = scratch("row-height");
    let (local, served) = (dir.join("local"), dir.join("served"));
    fill(&local, &served);
    harness.state_mut().list_local(&local);
    harness
        .state_mut()
        .tab
        .remote
        .set_listing("/".into(), local::list(&served).unwrap());
    harness.run_steps(4);
    let spacing = |h: &Harness<'_, App>, first: &str, second: &str| {
        h.get_by_label(second).rect().center().y - h.get_by_label(first).rect().center().y
    };
    let local_before = spacing(&harness, "photos", "site");
    let remote_before = spacing(&harness, "logs", "public_html");
    crate::native_menu::request_settings(&harness.ctx);
    harness.run_steps(4);
    harness.get_by_value("21.5 pt (default)").click();
    save(&mut harness, "row-height");
    assert!(harness.query_by_label("29.5 pt").is_none());
    for (label, delta, image) in [
        ("27.5 pt", 6.0, "row-max"),
        ("19.5 pt", -2.0, "row-small"),
        ("17.5 pt", -4.0, "row-min"),
    ] {
        harness.get_by_label(label).click();
        save(&mut harness, image);
        assert!((spacing(&harness, "photos", "site") - local_before - delta).abs() < 1.0);
        assert!((spacing(&harness, "logs", "public_html") - remote_before - delta).abs() < 1.0);
        if label != "17.5 pt" {
            harness.get_by_value(label).click();
            harness.run_steps(4);
        }
    }
    let mut saved = SavedMemory(None);
    eframe::App::save(harness.state_mut(), &mut saved);
    let restored: Settings = eframe::get_value(&saved, "settings").unwrap();
    assert_eq!(restored.row_padding, -2);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn site_manager_remembers_sizes() {
    let mut harness = harness(true);
    harness.state_mut().sites = vec![Site {
        protocol: Protocol::Ftp,
        ..Site::default()
    }];
    let window = |ctx: &egui::Context| {
        ctx.memory(|m| m.area_rect(egui::Id::new(Some("Site Manager"))).unwrap())
    };
    let list = |ctx: &egui::Context| {
        egui::PanelState::load(ctx, "site-manager-list".into())
            .unwrap()
            .outer_rect
    };
    harness.state_mut().open_site_manager(None);
    harness.run_steps(5);
    let initial = window(&harness.ctx);
    assert_eq!(initial.size(), egui::vec2(872.0, 470.0));
    assert!((list(&harness.ctx).width() - 264.0).abs() < 1.0);

    let corner = initial.right_bottom() - egui::vec2(2.0, 2.0);
    drag(&mut harness, corner, corner + egui::vec2(60.0, 40.0));
    assert!((list(&harness.ctx).width() - 264.0).abs() < 1.0);
    let divider = list(&harness.ctx).right_center();
    drag(&mut harness, divider, divider + egui::vec2(30.0, 0.0));
    let resized = window(&harness.ctx).size();
    assert!(resized.x > initial.width() && resized.y > initial.height());
    assert!((list(&harness.ctx).width() - 294.0).abs() < 1.0);

    harness.get_by_label("Cancel").click();
    harness.run_steps(3);
    assert!(harness.state().site_manager.is_none());
    let mut saved = SavedMemory(None);
    harness
        .ctx
        .memory(|m| eframe::set_value(&mut saved, "egui", m));
    let sites = harness.state().sites.clone();
    drop(harness);
    let mut harness = self::harness(true);
    harness.state_mut().sites = sites;
    harness
        .ctx
        .memory_mut(|m| *m = eframe::get_value(&saved, "egui").unwrap());
    harness.state_mut().open_site_manager(None);
    harness.run_steps(5);
    assert_eq!(window(&harness.ctx).size(), resized);
    assert!((list(&harness.ctx).width() - 294.0).abs() < 1.0);
}

#[test]
fn directory_change_scrolls_to_top() {
    let mut harness = harness(true);
    let rows = |prefix: &str, is_dir| {
        (0..80)
            .map(|i| Row {
                name: format!("{prefix}-{i:02}"),
                is_dir,
                symlink: false,
                size: 0,
                modified: None,
                permissions: None,
                owner: String::new(),
            })
            .collect()
    };
    for side in [Side::Local, Side::Remote] {
        let prefix = if side == Side::Local {
            "local"
        } else {
            "remote"
        };
        let show_listing = |h: &mut Harness<'_, App>, path: String, dirs| {
            let tab = &mut h.state_mut().tab;
            let pane = match side {
                Side::Local => &mut tab.local,
                Side::Remote => &mut tab.remote,
            };
            pane.set_listing(path, rows(prefix, dirs));
        };
        let first = format!("{prefix}-00");
        let last = format!("{prefix}-79");
        show_listing(&mut harness, "/parent".into(), true);
        harness.run_steps(4);
        let start = harness.get_by_label(&first).rect().center();
        let scroll_down = |harness: &mut Harness<'_, App>| {
            harness.hover_at(start);
            harness.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                delta: egui::vec2(0.0, -2000.0),
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(20);
            assert!(harness.query_by_label(&last).is_some());
        };
        scroll_down(&mut harness);
        show_listing(&mut harness, "/parent".into(), true);
        harness.run_steps(3);
        assert!(harness.query_by_label(&last).is_some());
        show_listing(&mut harness, format!("/parent/{last}"), false);
        harness.run_steps(3);
        assert_eq!(harness.get_by_label(&first).rect().center().y, start.y);
        scroll_down(&mut harness);
        show_listing(&mut harness, "/parent".into(), true);
        harness.run_steps(3);
        assert_eq!(harness.get_by_label(&first).rect().center().y, start.y);
    }
}

#[test]
fn file_columns_remember_widths() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let setup = || {
        let mut h = harness_with_step(true, 1.0 / 60.0);
        h.set_size(egui::vec2(1920.0, 800.0));
        h.state_mut().tab.local.set_listing("/".into(), vec![]);
        h.state_mut().tab.remote.set_listing("/".into(), vec![]);
        h
    };
    let sizes = |h: &Harness<'_, App>| {
        let mut labels = h.query_all_by_label("Size");
        [labels.next().unwrap().rect(), labels.next().unwrap().rect()]
    };
    let mut h = setup();
    save(&mut h, "file-columns");
    for (label, expected) in [
        ("Name", [13.5, 973.5]),
        ("Size", [409.0, 1321.0]),
        ("Type", [544.0, 1418.0]),
        ("Modified", [660.0, 1525.0]),
        ("Permissions", [813.0, 1668.0]),
    ] {
        let positions: Vec<_> = h
            .query_all_by_label(label)
            .map(|node| node.rect().left())
            .collect();
        assert_eq!(positions.len(), 2);
        for (x, target) in positions.into_iter().zip(expected) {
            assert!((x - target).abs() < 1.5, "{label}: {x} vs {target}");
        }
    }
    assert!((h.get_by_label("Owner/Group").rect().left() - 1774.0).abs() < 1.5);
    let initial = sizes(&h);
    for (rect, delta) in initial.into_iter().zip([-45.0, 30.0]) {
        let divider = rect.left_center() - egui::vec2(3.5, 0.0);
        drag(&mut h, divider, divider + egui::vec2(delta, 0.0));
    }
    let resized = sizes(&h);
    assert!((resized[0].left() - initial[0].left() + 45.0).abs() < 1.5);
    assert!((resized[1].left() - initial[1].left() - 30.0).abs() < 1.5);

    let mut saved = SavedMemory(None);
    h.ctx.memory(|m| eframe::set_value(&mut saved, "egui", m));
    drop(h);
    let mut restored = setup();
    restored
        .ctx
        .memory_mut(|m| *m = eframe::get_value(&saved, "egui").unwrap());
    // App::new installs the theme after eframe restores memory.
    theme::install(&restored.ctx);
    restored.run_steps(4);
    assert_eq!(sizes(&restored), resized);

    // Changing the split scales both Name columns without saving new ratios.
    let split = egui::PanelState::load(&restored.ctx, LOCAL_PANEL.into())
        .unwrap()
        .outer_rect
        .right_center();
    drag(&mut restored, split, split + egui::vec2(-80.0, 0.0));
    let scaled = sizes(&restored);
    let local_ratio = (resized[0].left() - 17.0) / 912.0;
    let remote_ratio = (resized[1].left() - 977.0) / 905.0;
    assert!((scaled[0].left() - resized[0].left() + 80.0 * local_ratio).abs() < 1.5);
    assert!((scaled[1].left() - resized[1].left() + 80.0 * (1.0 - remote_ratio)).abs() < 1.5);
    drag(&mut restored, split + egui::vec2(-80.0, 0.0), split);
    assert_eq!(sizes(&restored), resized);

    // Force the local columns down to their minima and scroll horizontally.
    let narrow = egui::pos2(350.0, split.y);
    drag(&mut restored, split, narrow);
    let before_scroll = sizes(&restored);
    restored.hover_at(before_scroll[0].center());
    restored.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        phase: egui::TouchPhase::Move,
        delta: egui::vec2(-80.0, 0.0),
        modifiers: egui::Modifiers::NONE,
    });
    restored.run_steps(20);
    assert!(sizes(&restored)[0].left() < before_scroll[0].left() - 40.0);
    drag(&mut restored, narrow, split);
    assert_eq!(sizes(&restored), resized);

    let divider = resized[0].left_center() - egui::vec2(3.5, 0.0);
    for _ in 0..2 {
        restored.hover_at(divider);
        restored.drag_at(divider);
        restored.drop_at(divider);
        restored.run_steps(4);
    }
    assert_eq!(sizes(&restored), [initial[0], resized[1]]);
}

#[test]
fn equalize_pane_widths() {
    let mut harness = harness_with_step(true, 1.0 / 60.0);
    let panel = |ctx: &egui::Context| {
        egui::PanelState::load(ctx, LOCAL_PANEL.into())
            .unwrap()
            .outer_rect
    };
    harness.run_steps(3);
    assert_eq!(panel(&harness.ctx).width(), 640.0);

    harness.set_size(egui::vec2(1920.0, 965.0));
    harness.run_steps(3);
    assert_eq!(panel(&harness.ctx).width(), 960.0);

    let divider = panel(&harness.ctx).right_center();
    let target = divider - egui::vec2(384.0, 0.0);
    drag(&mut harness, divider, target);
    assert_eq!(panel(&harness.ctx).width(), 576.0);

    // At 30%, the left pane hits its minimum, then recovers on enlargement.
    harness.set_size(egui::vec2(820.0, 800.0));
    harness.run_steps(3);
    assert_eq!(panel(&harness.ctx).width(), 260.0);
    harness.set_size(egui::vec2(1280.0, 800.0));
    harness.run_steps(3);
    assert_eq!(panel(&harness.ctx).width(), 384.0);

    let mut saved = SavedMemory(None);
    eframe::App::save(harness.state_mut(), &mut saved);
    let restored: Settings = eframe::get_value(&saved, "settings").unwrap();
    assert_eq!(restored.local_pane_ratio, 0.3);

    let divider = panel(&harness.ctx).right_center();
    for _ in 0..2 {
        harness.hover_at(divider);
        harness.drag_at(divider);
        harness.drop_at(divider);
        harness.run_steps(4);
    }
    assert_eq!(panel(&harness.ctx).width(), 640.0);
    harness.set_size(egui::vec2(820.0, 800.0));
    harness.run_steps(3);
    assert_eq!(panel(&harness.ctx).width(), 410.0);
    let divider = panel(&harness.ctx).right_center();
    drag(&mut harness, divider, divider + egui::vec2(80.0, 0.0));
    assert_eq!(panel(&harness.ctx).width(), 490.0);
    harness.get_by_label("View").click();
    harness.run_steps(2);
    harness.get_by_label("Equalize pane widths").click();
    harness.run_steps(3);
    assert_eq!(panel(&harness.ctx).width(), 410.0);
}

#[test]
fn hovering_another_menu_switches_to_it() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut harness = harness(true);
    harness.get_by_label("File").click();
    harness.run_steps(2);
    assert!(harness.query_by_label("Site Manager…").is_some());
    harness.get_by_label("Transfer").hover();
    harness.run_steps(3);
    assert!(
        harness
            .query_by_label("If the target file exists:")
            .is_some()
    );
    assert!(harness.query_by_label("Site Manager…").is_none());
    // Without a menu open, hovering opens nothing.
    harness.key_press(egui::Key::Escape);
    harness.run_steps(2);
    harness.get_by_label("View").hover();
    harness.run_steps(3);
    assert!(harness.query_by_label("Message log").is_none());
}

#[test]
fn ftps_certificate_then_listing() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("ftps");
    let (local, served) = (dir.join("local"), dir.join("served"));
    fill(&local, &served);
    let server = FtpTestServer::start(&served, true);
    let mut harness = harness(false);
    harness.state_mut().list_local(&local);
    harness.state_mut().settings.quick_host = format!("ftpes://127.0.0.1:{}", server.port);
    harness.state_mut().settings.quick_user = "test".into();
    harness.state_mut().quick_password = "test".into();
    let ctx = harness.ctx.clone();
    // Trusted certificates of this test only.
    let mut params = harness.state().params(Login {
        protocol: Protocol::Ftp,
        encryption: FtpEncryption::Explicit,
        host: "127.0.0.1".into(),
        port: server.port,
        username: "test".into(),
        auth: Auth::Password("test".into()),
        folder: String::new(),
        region: String::new(),
    });
    if let Params::Ftp(ftp) = &mut params {
        ftp.trusted_certs = dir.join("certs");
    }
    harness.state_mut().connect(
        &ctx,
        Attempt {
            params,
            remote_dir: String::new(),
        },
    );
    wait(&mut harness, "the certificate question", |app| {
        matches!(app.dialog, Some(Dialog::Certificate(..)))
    });
    save(&mut harness, "certificate");
    harness.get_by_label("Trust and connect").click();
    wait(&mut harness, "the listing", |app| {
        app.tab.state == ConnState::Connected && app.tab.remote.row("public_html").is_some()
    });
    assert_eq!(
        harness.state().tab.connection.as_ref().unwrap().security(),
        Security::Tls
    );
    // Upload over FTPS and see it arrive.
    harness
        .state_mut()
        .local_action(Action::Transfer(vec!["notes.md".into()]));
    wait(&mut harness, "the upload", |app| {
        app.tab.remote.row("notes.md").is_some()
    });
    assert_eq!(
        fs::read_to_string(served.join("notes.md")).unwrap(),
        "# Notes\n"
    );
    save(&mut harness, "ftps");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn s3_buckets_and_upload() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("s3");
    let (local, served) = (dir.join("local"), dir.join("served"));
    fill(&local, &served);
    fs::create_dir_all(served.join("backups")).unwrap();
    let server = S3TestServer::start(&served);
    let mut harness = harness(true);
    harness.state_mut().list_local(&local);
    let params = harness.state().params(Login {
        protocol: Protocol::S3,
        encryption: FtpEncryption::Plain,
        host: "127.0.0.1".into(),
        port: server.port,
        username: "AKTEST".into(),
        auth: Auth::Password("SECRETTEST".into()),
        folder: String::new(),
        region: String::new(),
    });
    let ctx = harness.ctx.clone();
    harness.state_mut().connect(
        &ctx,
        Attempt {
            params,
            remote_dir: String::new(),
        },
    );
    // The root lists the buckets.
    wait(&mut harness, "the buckets", |app| {
        app.tab.state == ConnState::Connected && app.tab.remote.row("backups").is_some()
    });
    harness
        .state_mut()
        .remote_action(Action::Open("backups".into()));
    wait(&mut harness, "the bucket", |app| {
        app.tab.remote.path == "/backups" && !app.tab.remote.busy
    });
    harness.state_mut().local_action(Action::Transfer(vec![
        "report-2026.pdf".into(),
        "site".into(),
    ]));
    wait(&mut harness, "the uploads", |app| {
        app.tab.remote.row("report-2026.pdf").is_some() && app.tab.remote.row("site").is_some()
    });
    assert_eq!(
        fs::read(served.join("backups/site/index.html")).unwrap(),
        b"<h1>hi</h1>"
    );
    save(&mut harness, "s3");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn edit_a_remote_file_and_upload_it_again() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("edit");
    let (local, served) = (dir.join("local"), dir.join("served"));
    fill(&local, &served);
    let server = TestServer::start(&served, &dir.join("known_hosts"));
    let mut harness = harness(false);
    harness.state_mut().list_local(&local);
    connect(&mut harness, &server);
    harness
        .state_mut()
        .remote_action(Action::Edit("deploy.sh".into()));
    wait(&mut harness, "the edited file opened", |_| {
        edit::OPENED
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.ends_with("deploy.sh"))
    });
    let copy = harness.state().tab.edits[0].local.clone();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "#!/bin/sh\n");
    // Saved in the editor (a second later: whole-second times).
    std::thread::sleep(Duration::from_millis(1100));
    fs::write(&copy, "#!/bin/sh\necho changed\n").unwrap();
    wait(&mut harness, "the question to upload", |app| {
        matches!(app.dialog, Some(Dialog::EditChanged { .. }))
    });
    save(&mut harness, "edit-changed");
    harness.get_by_label("Upload").click();
    wait(&mut harness, "the upload", |_| {
        fs::read_to_string(served.join("deploy.sh")).unwrap() == "#!/bin/sh\necho changed\n"
    });

    // A second tab connects to the same server; the first one stays.
    harness.state_mut().new_tab();
    assert_eq!(harness.state().tabs.len(), 2);
    connect(&mut harness, &server);
    harness.state_mut().switch_to(0);
    assert!(harness.state().tab.state == ConnState::Connected);
    assert_eq!(harness.state().tab.edits.len(), 1);
    harness.state_mut().close_tab(1);
    assert_eq!(harness.state().tabs.len(), 1);
    harness.state_mut().stop_editing("/deploy.sh");
    assert!(!copy.exists());
    harness.state_mut().disconnect();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn canceled_keychain_access_keeps_saved_password() {
    use crate::secrets;

    let mut harness = harness(true);
    let site = Site {
        host: "example.invalid".into(),
        ..Site::default()
    };
    let id = site.id.clone();
    secrets::store(&id, "test-only").unwrap();
    secrets::DENY_ACCESS.set(true);
    harness.state_mut().sites = vec![site];
    harness.state_mut().open_site_manager(None);
    harness.run_steps(5);
    harness.get_by_label("Load from Keychain").click();
    harness.run_steps(3);
    assert!(
        harness
            .query_by_label_contains("Keychain access was canceled")
            .is_some()
    );
    harness.get_by_label("Connect").click();
    harness.run_steps(3);
    assert!(harness.state().site_manager.is_some());
    assert!(harness.state().tab.site.is_none());
    harness.get_by_label("Save").click();
    harness.run_steps(3);
    assert!(harness.state().site_manager.is_none());
    secrets::DENY_ACCESS.set(false);
    assert!(secrets::load(&id).unwrap().as_deref() == Some("test-only"));
}
