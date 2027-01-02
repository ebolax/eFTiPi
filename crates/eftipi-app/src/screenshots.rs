//! The main scenes of the UI, driven against the SFTP server in the
//! process. With `EFTIPI_SCREENSHOTS=<dir>` they are rendered (wgpu)
//! and saved as PNGs there; without, they run headless as UI tests.

use crate::native_menu::{Action as MenuAction, request};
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

fn right_click_at(h: &mut Harness<'_, App>, pos: egui::Pos2) {
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_steps(3);
}

fn search_for_text_files(h: &mut Harness<'_, App>) {
    h.query_all_by_role(egui::accesskit::Role::TextInput)
        .last()
        .unwrap()
        .click();
    h.run_steps(2);
    h.event(egui::Event::Text("*.txt".into()));
    h.run_steps(2);
    h.get_by_label("Search").click();
    for _ in 0..100 {
        h.step();
        if h.query_by_label("Found 2").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(h.query_by_label("Found 2").is_some());
}

fn request_search_delete(h: &mut Harness<'_, App>, name: &str) {
    h.get_by_label(name).click_secondary();
    h.run_steps(3);
    let menu = h.get_by_label("Copy full path").rect();
    h.query_all_by_label("Delete")
        .min_by_key(|node| (node.rect().center() - menu.center()).length_sq() as i32)
        .unwrap()
        .click();
    h.run_steps(3);
    assert!(matches!(
        h.state().dialog,
        Some(Dialog::Delete {
            search_dirs: Some(_),
            ..
        })
    ));
}

#[test]
fn find_files_delete_folders() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for side in [Side::Local, Side::Remote] {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("base");
        let folder = base.join("nested/archive.txt");
        fs::create_dir_all(folder.join("sub")).unwrap();
        fs::write(folder.join("sub/match.txt"), "match").unwrap();
        fs::write(folder.join("other.bin"), "not a match").unwrap();
        fs::write(base.join("nested/archive.txt.bak"), "keep").unwrap();
        let mut h = harness(true);
        let _server = if side == Side::Remote {
            h.state_mut().list_local(root.path());
            let server = TestServer::start(&base, &root.path().join("known_hosts"));
            connect(&mut h, &server);
            Some(server)
        } else {
            h.state_mut().list_local(&base);
            None
        };
        h.state_mut().tab.focus = side;
        h.state_mut().open_search();
        h.run_steps(6);
        search_for_text_files(&mut h);
        request_search_delete(&mut h, "archive.txt");
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(folder.join("other.bin").exists());
        assert!(h.query_by_label("Found 2").is_some());

        // Replacing the folder with a link while confirmation is open
        // must not redirect a recursive deletion.
        request_search_delete(&mut h, "archive.txt");
        let original = folder.with_file_name("original");
        fs::rename(&folder, &original).unwrap();
        std::os::unix::fs::symlink("original", &folder).unwrap();
        h.key_press(egui::Key::Enter);
        wait(&mut h, "changed search result", |app| {
            app.log
                .iter()
                .any(|line| line.kind == LogKind::Error && line.text.contains("archive.txt"))
        });
        assert!(folder.is_symlink());
        assert!(original.join("other.bin").exists());
        fs::remove_file(&folder).unwrap();
        fs::rename(original, &folder).unwrap();
        h.run_steps(4);

        // Include both a directory and one of its descendants.
        h.get_by_label("match.txt")
            .click_modifiers(egui::Modifiers::COMMAND);
        h.run_steps(3);
        h.get_by_label("Delete").click();
        h.run_steps(3);
        let Some(Dialog::Delete {
            names,
            search_dirs: Some(dirs),
            ..
        }) = &h.state().dialog
        else {
            panic!("missing folder confirmation");
        };
        assert_eq!(names.len(), 1);
        assert!(dirs.contains(&names[0]));
        assert!(names[0].ends_with("/nested/archive.txt"));
        h.key_press(egui::Key::Enter);
        for _ in 0..100 {
            h.step();
            if h.query_by_label("Found 0").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!folder.exists());
        assert!(base.join("nested/archive.txt.bak").exists());
        assert!(h.query_by_label("Found 0").is_some());
        assert!(h.query_by_label("match.txt").is_none());
    }
}

#[test]
fn find_files_delete_local() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    let sub = root.path().join("nested");
    fs::create_dir(&sub).unwrap();
    fs::write(root.path().join("first.txt"), "keep").unwrap();
    fs::write(sub.join("first.txt"), "one").unwrap();
    fs::write(sub.join("second.txt"), "two").unwrap();
    let mut h = harness(true);
    h.state_mut().list_local(&sub);
    h.state_mut().open_search();
    h.state_mut().list_local(root.path());
    h.run_steps(6);
    search_for_text_files(&mut h);
    request_search_delete(&mut h, "second.txt");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(sub.join("second.txt").exists());
    assert!(h.state().dialog.is_none());
    assert!(h.query_by_label("Found 2").is_some());
    // A file replaced with a directory must never be removed recursively.
    request_search_delete(&mut h, "second.txt");
    fs::remove_file(sub.join("second.txt")).unwrap();
    fs::create_dir(sub.join("second.txt")).unwrap();
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(sub.join("second.txt").is_dir());
    assert!(h.query_by_label("Found 2").is_some());
    let other = root.path().join("other");
    fs::create_dir(&other).unwrap();
    h.state_mut().list_local(&other);
    h.run_steps(3);
    request_search_delete(&mut h, "first.txt");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!sub.join("first.txt").exists());
    assert!(root.path().join("first.txt").exists());
    assert!(h.query_by_label("Found 1").is_some());
}

#[test]
fn find_files_delete_remote() {
    use egui_kittest::kittest::NodeT;
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    let served = root.path().join("served");
    fs::create_dir_all(served.join("nested")).unwrap();
    fs::write(served.join("nested/first.txt"), "one").unwrap();
    fs::write(served.join("nested/second.txt"), "two").unwrap();
    let server = TestServer::start(&served, &root.path().join("known_hosts"));
    let mut h = harness(true);
    h.state_mut().list_local(root.path());
    connect(&mut h, &server);
    h.state_mut().tab.focus = Side::Remote;
    h.state_mut().open_search();
    h.run_steps(6);
    search_for_text_files(&mut h);
    fs::write(served.join("second.txt"), "keep").unwrap();
    let download = h.get_by_label("Download here").rect();
    let delete = h.get_by_label("Delete").rect();
    assert!(delete.left() > download.right());
    assert!((delete.center().y - download.center().y).abs() < 1.0);
    assert!(h.get_by_label("Delete").accesskit_node().is_disabled());
    h.get_by_label("second.txt").click();
    h.run_steps(3);
    h.get_by_label("Delete").click();
    h.run_steps(3);
    assert!(served.join("nested/second.txt").exists());
    assert!(
        matches!(&h.state().dialog, Some(Dialog::Delete { names, .. }) if names == &["/nested/second.txt"])
    );
    h.key_press(egui::Key::Enter);
    for _ in 0..100 {
        h.step();
        if h.query_by_label("Found 1").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(h.query_by_label("Found 1").is_some());
    assert!(h.query_by_label("second.txt").is_none());
    assert!(!served.join("nested/second.txt").exists());
    assert!(served.join("second.txt").exists());
    request_search_delete(&mut h, "first.txt");
    h.state_mut().disconnect();
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(served.join("nested/first.txt").exists());
}

#[test]
fn find_files_download_from_context_menu() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    let served = root.path().join("served");
    let local = root.path().join("local");
    fs::create_dir_all(served.join("nested")).unwrap();
    fs::create_dir(&local).unwrap();
    fs::write(served.join("nested/first.txt"), "one").unwrap();
    fs::write(served.join("nested/second.txt"), "two").unwrap();
    let server = TestServer::start(&served, &root.path().join("known_hosts"));
    let mut h = harness(true);
    h.state_mut().list_local(&local);
    connect(&mut h, &server);
    h.state_mut().tab.focus = Side::Remote;
    h.state_mut().open_search();
    h.run_steps(6);
    search_for_text_files(&mut h);
    h.get_by_label("first.txt").click();
    h.run_steps(2);
    h.get_by_label("second.txt").click_secondary();
    h.run_steps(3);
    h.query_all_by_label("Download here")
        .min_by_key(|n| n.rect().top() as i32)
        .unwrap()
        .click();
    wait(&mut h, "download search result", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .iter()
            .any(|i| i.state == State::Done)
    });
    assert_eq!(fs::read(local.join("second.txt")).unwrap(), b"two");
    assert!(!local.join("first.txt").exists());
    h.get_by_label("This computer").click();
    h.run_steps(3);
    assert!(h.query_by_label("Found 2").is_none());
    assert!(h.query_by_label("Upload here").is_some());
}

#[test]
fn find_files_columns_scale_and_resize() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = harness_with_step(true, 1.0 / 60.0);
    h.state_mut().tab.local.set_listing("/".into(), vec![]);
    h.state_mut().open_search();
    h.run_steps(6);
    let window = |h: &Harness<'_, App>| {
        h.ctx
            .memory(|m| m.area_rect(egui::Id::new("find-files")).unwrap())
    };
    let initial = window(&h);
    let corner = initial.right_bottom() - egui::vec2(2.0, 2.0);
    drag(
        &mut h,
        corner,
        corner + egui::vec2(783.0 - initial.width(), 0.0),
    );
    let resized = window(&h);
    assert!(resized.width() > initial.width());
    let directory = h.get_by_label("Directory").rect();
    for (label, expected) in [("Directory", 258.0), ("Size", 443.0), ("Modified", 562.0)] {
        let header = h
            .query_all_by_label(label)
            .find(|n| (n.rect().center().y - directory.center().y).abs() < 1.0)
            .unwrap();
        let offset = header.rect().left() - resized.left();
        assert!(
            (offset - expected).abs() < 4.0,
            "{label}: {offset}, window {resized:?}"
        );
    }
    let divider = directory.left_center() - egui::vec2(3.5, 0.0);
    drag(&mut h, divider, divider + egui::vec2(30.0, 0.0));
    assert!((h.get_by_label("Directory").rect().left() - directory.left() - 30.0).abs() < 1.5);
}

#[test]
fn find_files_window_and_context_menu() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    let sub = root.path().join("nested");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("first.txt"), "one").unwrap();
    fs::write(sub.join("second.txt"), "two").unwrap();
    let mut h = harness(true);
    h.state_mut().list_local(root.path());
    h.state_mut().open_search();
    h.run_steps(6);
    let footer = h.get_by_label("Show in the list").rect().bottom();
    h.run_steps(32);
    assert!((h.get_by_label("Show in the list").rect().bottom() - footer).abs() < 2.0);
    assert!(footer - h.get_by_label("This computer").rect().top() < 400.0);
    search_for_text_files(&mut h);
    h.get_by_label("first.txt").click();
    h.run_steps(2);
    h.get_by_label("second.txt").click_secondary();
    h.run_steps(3);
    assert!(h.query_by_label("Copy full path").is_some());
    assert_eq!(h.query_all_by_label("Upload here").count(), 2);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Copy full path").is_none());
    assert!(h.state().search.is_some());
    h.get_by_label("second.txt").click_secondary();
    h.run_steps(3);
    h.query_all_by_label("Show in the list")
        .min_by_key(|n| n.rect().top() as i32)
        .unwrap()
        .click();
    h.run_steps(3);
    assert_eq!(h.state().tab.local.selected(), ["second.txt"]);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().search.is_none());
}

#[test]
fn file_context_menu_in_empty_space() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("empty-space");
    fs::write(dir.join("notes.md"), "notes").unwrap();
    let mut h = harness(true);
    let app = h.state_mut();
    app.list_local(&dir);
    app.tab.local.select("notes.md");
    app.tab.remote.set_listing("/".into(), vec![]);
    app.tab.state = ConnState::Connected;
    h.run_steps(4);

    let mut headers: Vec<_> = h
        .query_all_by_label("Name")
        .map(|n| n.rect().center())
        .collect();
    headers.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert_eq!(headers.len(), 2);
    for (side, header) in [Side::Local, Side::Remote].into_iter().zip(headers) {
        right_click_at(&mut h, header + egui::vec2(30.0, 90.0));
        assert!(h.query_by_label("Open with the system's app").is_none());
        assert!(h.query_by_label("View/Edit").is_none());
        h.get_by_label("Create directory").click();
        h.run_steps(3);
        assert!(
            matches!(h.state().dialog, Some(Dialog::Mkdir { side: target, .. }) if target == side)
        );
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!(h.state().tab.local.selected(), ["notes.md"]);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn shift_arrows_extend_and_shrink_both_file_panes() {
    use egui::{Key, Modifiers};

    let dir = tempfile::tempdir().unwrap();
    let files = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"];
    for file in files {
        fs::write(dir.path().join(file), "").unwrap();
    }
    let mut h = harness(true);
    h.state_mut().list_local(dir.path());
    let tab = &mut h.state_mut().tab;
    tab.remote.set_listing("/".into(), tab.local.rows.clone());
    tab.state = ConnState::Connected;
    for side in [Side::Local, Side::Remote] {
        let tab = &mut h.state_mut().tab;
        tab.focus = side;
        match side {
            Side::Local => tab.local.select("c.txt"),
            Side::Remote => tab.remote.select("c.txt"),
        }
        h.run_steps(3);
        let mut check = |modifiers, key, expected: &[&str]| {
            h.key_press_modifiers(modifiers, key);
            h.run_steps(2);
            let tab = &h.state().tab;
            let pane = match side {
                Side::Local => &tab.local,
                Side::Remote => &tab.remote,
            };
            assert_eq!(pane.selected(), expected, "{side:?} {key:?}");
        };
        check(Modifiers::SHIFT, Key::ArrowDown, &files[2..4]);
        check(Modifiers::SHIFT, Key::ArrowDown, &files[2..]);
        check(Modifiers::SHIFT, Key::ArrowUp, &files[2..4]);
        check(Modifiers::SHIFT, Key::ArrowUp, &files[2..3]);
        check(Modifiers::SHIFT, Key::ArrowUp, &files[1..3]);
        check(Modifiers::SHIFT, Key::ArrowUp, &files[..3]);
        check(Modifiers::NONE, Key::ArrowDown, &files[1..2]);
        check(Modifiers::SHIFT, Key::End, &files[1..]);
        check(Modifiers::SHIFT, Key::Home, &files[..2]);
        check(Modifiers::COMMAND | Modifiers::SHIFT, Key::End, &files);
    }
}

#[test]
fn keyboard_non_adjacent_selection_in_both_panes() {
    use egui::{Key, Modifiers};

    let dir = tempfile::tempdir().unwrap();
    for file in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"] {
        fs::write(dir.path().join(file), "").unwrap();
    }
    let mut h = harness(true);
    h.state_mut().list_local(dir.path());
    let tab = &mut h.state_mut().tab;
    tab.remote.set_listing("/".into(), tab.local.rows.clone());
    tab.state = ConnState::Connected;
    h.run_steps(4);

    for side in [Side::Local, Side::Remote] {
        h.state_mut().tab.focus = side;
        let selected = |h: &Harness<'_, App>| match side {
            Side::Local => h.state().tab.local.selected(),
            Side::Remote => h.state().tab.remote.selected(),
        };
        h.key_press(Key::ArrowDown);
        h.run_steps(3);
        for (label, expected) in [
            ("c.txt", &["a.txt"][..]),
            ("e.txt", &["a.txt", "c.txt"][..]),
        ] {
            for _ in 0..2 {
                h.key_press_modifiers(Modifiers::COMMAND, Key::ArrowDown);
                h.run_steps(3);
            }
            assert_eq!(selected(&h), expected);
            let pos = h
                .query_all_by_label(label)
                .nth(usize::from(side == Side::Remote))
                .unwrap()
                .rect()
                .center();
            assert!(
                h.output().shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(r) if r.stroke.color == theme::ACCENT && r.stroke.width == 1.0
                        && r.rect.height() < 32.0 && r.rect.contains(pos)
                )),
                "no focus outline on {side:?} {label}"
            );
            h.key_press(Key::Space);
            h.run_steps(3);
        }
        assert_eq!(selected(&h), ["a.txt", "c.txt", "e.txt"]);
        h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::ArrowUp);
        h.run_steps(3);
        assert_eq!(selected(&h), ["a.txt", "c.txt", "e.txt"]);
        h.key_press(Key::Space);
        h.run_steps(3);
        assert_eq!(selected(&h), ["a.txt", "c.txt"]);
        h.key_press_modifiers(Modifiers::COMMAND, Key::ArrowUp);
        h.run_steps(3);
        h.key_press(Key::Space);
        h.run_steps(3);
        assert_eq!(selected(&h), ["a.txt", "c.txt", "d.txt"]);
    }
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run_steps(4);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().tab.remote.selected().len(), 3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().tab.local.selected().is_empty());
    assert!(h.state().tab.remote.selected().is_empty());
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(h.state().tab.remote.selected(), ["d.txt"]);
}

#[test]
fn option_tab_switches_file_panes() {
    use egui::{Key, Modifiers};

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("first.txt"), "first").unwrap();
    fs::write(dir.path().join("second.txt"), "second").unwrap();
    let mut h = harness(true);
    h.state_mut().list_local(dir.path());
    h.run_steps(3);
    let switch = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::ALT, Key::Tab);
        h.run_steps(3);
    };
    switch(&mut h);
    assert_eq!(h.state().tab.focus, Side::Local);

    let tab = &mut h.state_mut().tab;
    tab.remote.set_listing("/".into(), tab.local.rows.clone());
    tab.state = ConnState::Connected;
    tab.local.select("first.txt");
    h.run_steps(3);
    switch(&mut h);
    assert!(h.state().tab.remote.focused);
    assert!(!h.state().tab.local.focused);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(h.state().tab.remote.selected(), ["first.txt"]);
    switch(&mut h);
    assert!(h.state().tab.local.focused);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(h.state().tab.local.selected(), ["second.txt"]);
    assert_eq!(h.state().tab.remote.selected(), ["first.txt"]);

    let path = h.state().tab.local.path.clone();
    h.query_all_by_value(&path).next().unwrap().click();
    h.run_steps(3);
    switch(&mut h);
    assert_eq!(h.state().tab.focus, Side::Local);
    h.state_mut().new_tab();
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::CTRL, Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().active, 0);
    assert_eq!(h.state().tab.local.selected(), ["second.txt"]);
}

#[test]
fn file_context_menu_shortcuts() {
    use egui::{Key, Modifiers};

    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("file-menu");
    fs::write(dir.join("notes.md"), "notes").unwrap();
    fs::create_dir(dir.join("photos")).unwrap();
    let mut h = harness(true);
    let app = h.state_mut();
    app.list_local(&dir);
    app.tab
        .remote
        .set_listing("/".into(), app.tab.local.rows.clone());
    app.tab.state = ConnState::Connected;
    app.tab.focus = Side::Local;
    h.run_steps(4);

    h.key_press_modifiers(Modifiers::CTRL, Key::Enter);
    h.run_steps(4);
    assert!(h.get_by_label("Create directory").is_focused());
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    assert!(h.get_by_label("Refresh").is_focused());
    h.key_press(Key::Escape);
    h.run_steps(3);

    for (side, label) in [
        (Side::Local, "Open with the system's app"),
        (Side::Remote, "View/Edit"),
    ] {
        let tab = &mut h.state_mut().tab;
        tab.focus = side;
        match side {
            Side::Local => tab.local.select("notes.md"),
            Side::Remote => tab.remote.select("notes.md"),
        }
        for (modifiers, key) in [(Modifiers::SHIFT, Key::F10), (Modifiers::CTRL, Key::Enter)] {
            h.key_press_modifiers(modifiers, key);
            h.run_steps(4);
            h.key_press(Key::ArrowDown);
            h.run_steps(3);
            assert!(h.get_by_label(label).is_focused(), "{side:?} {key:?}");
            let tab = &h.state().tab;
            let pane = if side == Side::Local {
                &tab.local
            } else {
                &tab.remote
            };
            assert_eq!(pane.selected(), ["notes.md"]);
            assert!(h.state().tab.transfers.queue().items.is_empty());
            h.key_press(Key::Escape);
            h.run_steps(3);
            assert!(h.query_by_label(label).is_none());
        }
    }

    h.state_mut().tab.remote.select_all();
    h.key_press_modifiers(Modifiers::CTRL, Key::Enter);
    h.run_steps(4);
    assert!(h.query_by_label("Create directory").is_some());
    assert!(h.query_by_label("View/Edit").is_none());
    // Rename is disabled for a multiple selection.
    for label in ["Create directory", "Refresh", "File permissions…"] {
        h.key_press(Key::ArrowDown);
        h.run_steps(3);
        assert!(h.get_by_label(label).is_focused());
    }
    assert_eq!(h.state().tab.remote.selected().len(), 2);
    assert!(h.state().tab.transfers.queue().items.is_empty());
    h.key_press(Key::Escape);
    h.run_steps(3);

    h.state_mut().tab.focus = Side::Local;
    h.state_mut().tab.local.select("photos");
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run_steps(4);
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    assert!(h.get_by_label("Delete").is_focused());
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(matches!(h.state().dialog, Some(Dialog::Delete { .. })));
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().tab.local.path.ends_with("/photos"));

    let path = h.state().tab.local.path.clone();
    h.query_all_by_value(&path).next().unwrap().click();
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run_steps(4);
    assert!(!egui::Popup::is_any_open(&h.ctx));

    h.state_mut().tab.remote.select("notes.md");
    h.get_by_label("notes.md").click_secondary();
    h.run_steps(4);
    assert!(h.query_by_label("View/Edit").is_some());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn failed_transfer_context_menu_covers_row() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = harness(true);
    let app = h.state_mut();
    app.tab.transfers.add(
        "test",
        vec![NewItem {
            direction: Direction::Upload,
            local: "example.txt".into(),
            remote: "/example.txt".into(),
            is_dir: false,
            size: 4,
        }],
    );
    app.tab.transfers.queue().items[0].state = State::Failed("Permission denied".into());
    app.queue_tab = QueueTab::Failed;
    h.run_steps(4);

    for label in [
        "example.txt",
        "/example.txt",
        "4 bytes",
        "Permission denied",
    ] {
        h.get_by_label(label).click_secondary();
        h.run_steps(3);
        assert!(h.query_by_label("Retry").is_some(), "{label}");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_label("Retry").is_none());
    }

    // Failed transfers have an empty progress cell.
    let pos = egui::pos2(
        h.get_by_label("Progress").rect().center().x,
        h.get_by_label("example.txt").rect().center().y,
    );
    right_click_at(&mut h, pos);
    h.get_by_label("Remove").click();
    h.run_steps(3);
    assert!(h.state().tab.transfers.queue().items.is_empty());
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
    for label in [
        "Overwrite if different size",
        "Overwrite if different size or source newer",
        "Rename",
    ] {
        assert!(harness.query_by_label(label).is_some());
    }
    harness.set_size(egui::vec2(760.0, 480.0));
    harness.run_steps(5);
    assert!(harness.get_by_label("OK").rect().bottom() <= 480.0);
    assert!(harness.get_by_label("The file already exists").rect().top() >= 0.0);
    harness.get_by_label("OK").click();
    harness.run_steps(3);
    harness.set_size(egui::vec2(1280.0, 800.0));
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
    // A decision for the two matching files must not change the next copy.
    fs::write(local.join("deploy.sh"), "local").unwrap();
    harness.state_mut().remote_action(Action::Transfer(vec![
        "deploy.sh".into(),
        "database.sql.gz".into(),
    ]));
    wait(&mut harness, "two conflicts", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .iter()
            .filter(|i| matches!(i.state, State::Asking(_)))
            .count()
            == 2
    });
    harness.run_steps(4);
    harness.get_by_label("Skip").click();
    harness.run_steps(2);
    harness
        .get_by_label("Do this for the other file too")
        .click();
    harness.run_steps(2);
    harness.get_by_label("OK").click();
    wait(&mut harness, "both skipped", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .iter()
            .filter(|i| matches!(i.state, State::Skipped(_)))
            .count()
            == 2
    });
    harness.run_steps(4);
    harness.get_by_label("Failed transfers  0");
    harness.get_by_label("Successful transfers  3").click();
    harness.run_steps(4);
    assert_eq!(
        harness.get_all_by_label("Skipped: the file exists").count(),
        2
    );
    harness.get_by_label("Queued files  0").click();
    harness.run_steps(4);
    assert_eq!(harness.state().settings.exists, Exists::Ask);
    assert_eq!(harness.state().tab.transfers.queue().policy, Exists::Ask);
    assert!(harness.state().exists_all);
    let mut saved = SavedMemory(None);
    eframe::App::save(harness.state_mut(), &mut saved);
    let mut restarted = self::harness(true);
    restarted.state_mut().settings = eframe::get_value(&saved, "settings").unwrap();
    assert!(!restarted.state().exists_all);

    // Keep the checkbox through cancellation, then uncheck it for subsequent copies.
    for (expected, uncheck) in [(true, false), (true, true), (false, false)] {
        harness
            .state_mut()
            .remote_action(Action::Transfer(vec!["deploy.sh".into()]));
        wait(&mut harness, "another conflict", |app| {
            app.tab
                .transfers
                .queue()
                .items
                .iter()
                .any(|i| matches!(i.state, State::Asking(_)))
        });
        harness.run_steps(4);
        assert_eq!(harness.state().exists_all, expected);
        if uncheck {
            harness
                .get_by_label("Apply to remaining conflicts in this transfer")
                .click();
            harness.run_steps(2);
            assert!(!harness.state().exists_all);
        }
        harness.key_press(egui::Key::Escape);
        harness.run_steps(4);
        assert!(harness.query_by_label("Cancel transfer").is_none());
        assert_eq!(
            harness
                .state()
                .tab
                .transfers
                .queue()
                .items
                .last()
                .unwrap()
                .state,
            State::Cancelled
        );
    }
    assert_eq!(
        fs::read_to_string(local.join("deploy.sh")).unwrap(),
        "local"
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
    harness.get_by_label("Close").click();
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

fn drag_entry(h: &mut Harness<'_, App>, from: &str, to: &str) {
    h.run_steps(4);
    let start = h.get_by_label(from).rect().center();
    let end = h.get_by_label(to).rect().center();
    drag(h, start, end);
}

#[test]
fn folder_drop_root_has_no_parent() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("first.txt"), "first").unwrap();
    let mut h = harness(true);
    let tab = &mut h.state_mut().tab;
    tab.local
        .set_listing("/".into(), local::list(root.path()).unwrap());
    tab.remote.set_listing("/".into(), vec![]);
    tab.state = ConnState::Connected;
    tab.focus = Side::Remote;
    h.run_steps(4);
    assert!(h.query_by_label("..").is_none());
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F10);
    h.run_steps(4);
    assert!(h.get_by_label("Create directory").is_focused());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    h.get_by_label("first.txt").click();
    h.run_steps(3);
    assert_eq!(h.state().tab.local.selected(), ["first.txt"]);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Enter);
    h.run_steps(4);
    assert!(h.query_by_label("Open with the system's app").is_some());
}

#[derive(Debug)]
struct FinderFile(PathBuf);

impl egui::DroppedFile for FinderFile {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[test]
fn folder_drop_from_finder() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    let served = root.path().join("served");
    let source = root.path().join("outside");
    fs::create_dir_all(served.join("sub/images")).unwrap();
    fs::create_dir_all(source.join("docs")).unwrap();
    fs::write(source.join("docs/index"), "page").unwrap();
    fs::write(source.join("note"), "text").unwrap();
    let server = TestServer::start(&served, &root.path().join("known_hosts"));
    let mut h = harness(true);
    h.state_mut().list_local(root.path());
    connect(&mut h, &server);
    h.state_mut().remote_action(Action::Open("sub".into()));
    wait(&mut h, "remote subfolder", |app| {
        app.tab.remote.path == "/sub"
    });
    for (label, folder, names) in [
        ("images", Some("images"), &["note", "docs"][..]),
        ("..", Some(".."), &["note"][..]),
        ("Name", None, &["note"][..]),
    ] {
        h.run_steps(4);
        let pos = h
            .query_all_by_label(label)
            .map(|n| n.rect().center())
            .max_by_key(|p| p.x as i32)
            .unwrap();
        h.input_mut()
            .hovered_files
            .push(egui::HoveredFile::default());
        h.hover_at(pos);
        h.run_steps(2);
        assert_eq!(h.state().tab.remote.drop_folder.as_deref(), folder);
        assert_eq!(drop_outline(&h, pos).height() < 40.0, folder.is_some());
        h.input_mut().hovered_files.clear();
        for name in names {
            h.input_mut()
                .dropped_files
                .push(std::sync::Arc::new(FinderFile(source.join(name))));
        }
        h.run_steps(2);
    }
    wait(&mut h, "Finder uploads", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .iter()
            .filter(|i| !i.is_dir && i.state == State::Done)
            .count()
            == 4
    });
    for name in ["sub/images/note", "note", "sub/note"] {
        assert_eq!(fs::read(served.join(name)).unwrap(), b"text");
    }
    assert_eq!(
        fs::read(served.join("sub/images/docs/index")).unwrap(),
        b"page"
    );
    assert_eq!(h.state().tab.remote.path, "/sub");
    assert!(source.join("docs/index").exists());

    // A drop can arrive without a previous hover frame.
    fs::write(source.join("note"), "changed").unwrap();
    h.run_steps(3);
    let images = h.get_by_label("images").rect().center();
    h.hover_at(images);
    h.input_mut()
        .dropped_files
        .push(std::sync::Arc::new(FinderFile(source.join("note"))));
    wait(&mut h, "Finder upload conflict", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .iter()
            .any(|i| i.remote == "/sub/images/note" && matches!(i.state, State::Asking(_)))
    });
    assert_eq!(fs::read(served.join("sub/images/note")).unwrap(), b"text");
}

#[test]
fn folder_drop_parent_move_and_copy() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    let local = root.path().join("local");
    let served = root.path().join("served");
    fs::create_dir_all(local.join("sub/docs")).unwrap();
    fs::create_dir_all(served.join("sub/images")).unwrap();
    fs::write(local.join("sub/docs/readme"), "text").unwrap();
    fs::write(served.join("sub/images/photo"), "image").unwrap();
    fs::write(local.join("sub/local.txt"), "local").unwrap();
    fs::write(served.join("sub/remote.txt"), "remote").unwrap();
    let server = TestServer::start(&served, &root.path().join("known_hosts"));
    let mut h = harness(true);
    h.state_mut().list_local(&local.join("sub"));
    connect(&mut h, &server);
    h.run_steps(4);
    assert_eq!(h.query_all_by_label("..").count(), 1);
    h.state_mut().remote_action(Action::Open("sub".into()));
    wait(&mut h, "remote subfolder", |app| {
        app.tab.remote.path == "/sub"
    });

    let mut drop_on_parent = |name: &str, side: Side| {
        h.run_steps(4);
        let start = h.get_by_label(name).rect().center();
        let mut parents: Vec<_> = h
            .query_all_by_label("..")
            .map(|n| n.rect().center())
            .collect();
        parents.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!(parents.len(), 2);
        drag(&mut h, start, parents[usize::from(side == Side::Remote)]);
    };
    drop_on_parent("docs", Side::Remote);
    drop_on_parent("remote.txt", Side::Local);
    drop_on_parent("local.txt", Side::Local);
    drop_on_parent("images", Side::Remote);

    wait(&mut h, "parent copies and moves", |app| {
        app.tab.remote.row("images").is_none()
            && app
                .tab
                .transfers
                .queue()
                .items
                .iter()
                .filter(|i| !i.is_dir && i.state == State::Done)
                .count()
                == 2
    });
    assert_eq!(fs::read(served.join("docs/readme")).unwrap(), b"text");
    assert_eq!(fs::read(local.join("remote.txt")).unwrap(), b"remote");
    assert!(local.join("sub/docs/readme").exists());
    assert!(served.join("sub/remote.txt").exists());
    assert_eq!(fs::read(local.join("local.txt")).unwrap(), b"local");
    assert_eq!(fs::read(served.join("images/photo")).unwrap(), b"image");
    assert!(!local.join("sub/local.txt").exists());
    assert!(!served.join("sub/images").exists());
    assert_eq!(h.state().tab.remote.path, "/sub");
    assert!(h.state().tab.local.path.ends_with("/sub"));
}

fn choose_move(h: &mut Harness<'_, App>, choice: &str) {
    h.run_steps(3);
    h.get_by_label(choice).click();
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(4);
}

#[test]
fn folder_drop_move_conflicts() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for remote in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("data");
        let dest = dir.join("destination");
        for folder in [&dir, &dest] {
            fs::create_dir_all(folder.join("docs/nested")).unwrap();
            fs::write(folder.join("docs/nested/shared"), "old").unwrap();
            fs::write(folder.join("report.txt"), "old").unwrap();
            fs::write(folder.join("both.txt"), "old").unwrap();
        }
        fs::create_dir(dir.join("docs/linked")).unwrap();
        fs::write(dir.join("docs/linked/private"), "preserve").unwrap();
        std::os::unix::fs::symlink("linked", dir.join("docs/shortcut")).unwrap();
        fs::write(dir.join("docs/nested/shared"), "new").unwrap();
        fs::write(dir.join("docs/new"), "incoming").unwrap();
        fs::write(dest.join("docs/nested/keep"), "keep").unwrap();
        fs::write(dir.join("report.txt"), "new").unwrap();
        fs::write(dir.join("both.txt"), "incoming").unwrap();
        fs::write(dest.join("both 1.txt"), "keep").unwrap();

        let mut h = harness(true);
        let server = remote.then(|| TestServer::start(&dir, &root.path().join("known_hosts")));
        if let Some(server) = &server {
            connect(&mut h, server);
        } else {
            h.state_mut().list_local(&dir);
        }
        for (name, choice) in [
            ("report.txt", "Overwrite"),
            ("both.txt", "Rename"),
            ("docs", "Overwrite"),
        ] {
            drag_entry(&mut h, name, "destination");
            wait(&mut h, "move question", |app| {
                !app.tab.move_conflicts.is_empty()
            });
            h.run_steps(3);
            if name == "docs" {
                assert!(h.query_by_label("The folder already exists").is_some());
                assert!(h.query_by_label("Overwrite if source newer").is_none());
                assert_eq!(fs::read(dest.join("docs/nested/shared")).unwrap(), b"old");
            }
            assert!(dir.join(name).exists());
            choose_move(&mut h, choice);
            wait(&mut h, "move listing", |app| {
                let pane = if remote {
                    &app.tab.remote
                } else {
                    &app.tab.local
                };
                pane.row(name).is_none()
            });
            assert!(!dir.join(name).exists());
        }
        assert_eq!(fs::read(dest.join("report.txt")).unwrap(), b"new");
        assert_eq!(fs::read(dest.join("both.txt")).unwrap(), b"old");
        assert_eq!(fs::read(dest.join("both 1.txt")).unwrap(), b"keep");
        assert_eq!(fs::read(dest.join("both 2.txt")).unwrap(), b"incoming");
        assert_eq!(fs::read(dest.join("docs/nested/shared")).unwrap(), b"new");
        assert_eq!(fs::read(dest.join("docs/nested/keep")).unwrap(), b"keep");
        assert_eq!(fs::read(dest.join("docs/new")).unwrap(), b"incoming");
        assert!(dest.join("docs/shortcut").is_symlink());
        assert_eq!(
            fs::read(dest.join("docs/shortcut/private")).unwrap(),
            b"preserve"
        );
    }
}

#[test]
fn folder_drop_local_move() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::create_dir(dir.join("destination")).unwrap();
    fs::create_dir(dir.join("source-dir")).unwrap();
    fs::write(dir.join("source-dir/child"), "child").unwrap();
    fs::write(dir.join("source.txt"), "file").unwrap();
    fs::write(dir.join("source-old"), "original").unwrap();
    fs::write(dir.join("destination/source-old"), "keep").unwrap();
    let mut h = harness(true);
    h.state_mut().list_local(dir);
    let pane = &mut h.state_mut().tab.local;
    pane.filter = "source".into();
    pane.select_all();
    pane.filter.clear();
    drag_entry(&mut h, "source.txt", "source-dir");
    assert!(dir.join("source.txt").exists());
    drag_entry(&mut h, "source.txt", "destination");
    wait(&mut h, "local move question", |app| {
        !app.tab.move_conflicts.is_empty()
    });
    h.run_steps(3);
    assert!(h.query_by_label("The file already exists").is_some());
    assert!(h.query_by_label("Resume").is_none());
    choose_move(&mut h, "Skip");
    wait(&mut h, "remaining local move", |app| {
        app.tab.local.row("source.txt").is_none()
    });
    assert!(!dir.join("source.txt").exists());
    assert!(!dir.join("source-dir").exists());
    assert_eq!(
        fs::read(dir.join("destination/source.txt")).unwrap(),
        b"file"
    );
    assert_eq!(
        fs::read(dir.join("destination/source-dir/child")).unwrap(),
        b"child"
    );
    assert_eq!(fs::read(dir.join("source-old")).unwrap(), b"original");
    assert_eq!(
        fs::read(dir.join("destination/source-old")).unwrap(),
        b"keep"
    );
    assert!(h.state().tab.local.row("source.txt").is_none());
}

fn drop_outline(h: &Harness<'_, App>, row: egui::Pos2) -> egui::Rect {
    h.output()
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r)
                if r.stroke.color == theme::ACCENT
                    && r.stroke.width == 2.0
                    && r.rect.contains(row) =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("blue drop outline")
}

#[test]
fn folder_drop_scroll_during_drag() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    for i in 0..60 {
        fs::create_dir(root.path().join(format!("local-{i}"))).unwrap();
    }
    let mut h = harness_with_step(true, 1.0 / 60.0);
    h.state_mut().list_local(root.path());
    let tab = &mut h.state_mut().tab;
    let mut rows = tab.local.rows.clone();
    for row in &mut rows {
        row.name = row.name.replace("local", "remote");
    }
    tab.remote.set_listing("/".into(), rows);
    tab.state = ConnState::Connected;
    h.run_steps(5);
    let start = h.get_by_label("local-0").rect().center();
    let row = h.get_by_label("remote-3").rect().center();
    let header = h
        .query_all_by_label("Name")
        .map(|n| n.rect().center())
        .max_by_key(|p| p.x as i32)
        .unwrap();
    h.hover_at(start);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(header);
    h.run_steps(3);
    let panel = drop_outline(&h, row);
    h.hover_at(panel.center_bottom() - egui::vec2(0.0, 3.0));
    h.run_steps(24);
    let scrolled = h.get_by_label("remote-3").rect().center().y;
    assert!(
        (10.0..40.0).contains(&(row.y - scrolled)),
        "before {} after {scrolled}",
        row.y
    );
    h.hover_at(panel.center());
    h.run_steps(3);
    let stopped = h.get_by_label("remote-3").rect().center().y;
    h.run_steps(8);
    assert_eq!(h.get_by_label("remote-3").rect().center().y, stopped);
    h.hover_at(panel.center_top() + egui::vec2(0.0, 3.0));
    h.run_steps(32);
    assert_eq!(h.get_by_label("remote-3").rect().center(), row);
    let wheel = |h: &mut Harness<'_, App>, pos, delta| {
        h.hover_at(pos);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            delta: egui::vec2(0.0, delta),
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(24);
    };
    wheel(&mut h, panel.center(), -2000.0);
    assert!(h.query_by_label("remote-59").is_some());
    assert_eq!(h.get_by_label("local-0").rect().center(), start);
    wheel(&mut h, panel.center(), 2000.0);
    assert_eq!(h.get_by_label("remote-3").rect().center(), row);
    wheel(&mut h, start, -2000.0);
    assert_eq!(h.state().tab.local.selected(), ["local-0"]);
    let target = h.get_by_label("local-56").rect().center();
    h.hover_at(target);
    h.run_steps(3);
    h.drop_at(target);
    h.run_steps(3);
    wait(&mut h, "move after scrolling", |app| {
        app.tab.local.row("local-0").is_none()
    });
    assert!(root.path().join("local-56/local-0").is_dir());

    // Finder drags have no in-app mouse button press.
    h.input_mut()
        .hovered_files
        .push(egui::HoveredFile::default());
    h.hover_at(panel.center_bottom() - egui::vec2(0.0, 3.0));
    h.run_steps(24);
    assert!(h.state().tab.remote.drop_folder.is_none());
    assert!(h.get_by_label("remote-3").rect().center().y < row.y - 10.0);
    h.input_mut().hovered_files.clear();
    h.run_steps(3);
    let stopped = h.get_by_label("remote-3").rect().center();
    h.run_steps(8);
    assert_eq!(h.get_by_label("remote-3").rect().center(), stopped);
}

#[test]
fn folder_drop_at_pane_edges_uses_current_directory() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    let local = root.path().join("local");
    let served = root.path().join("served");
    for i in 0..40 {
        fs::create_dir_all(local.join(format!("full/local-{i}"))).unwrap();
        fs::create_dir_all(served.join(format!("remote-{i}"))).unwrap();
    }
    fs::write(local.join("upload.txt"), "upload").unwrap();
    fs::write(served.join("remote-0/download.txt"), "download").unwrap();
    let server = TestServer::start(&served, &root.path().join("known_hosts"));
    let mut h = harness(true);
    h.state_mut().list_local(&local);
    connect(&mut h, &server);

    for (source, folder, side) in [
        ("upload.txt", "remote-2", Side::Remote),
        ("download.txt", "local-2", Side::Local),
    ] {
        h.run_steps(4);
        let start = h.get_by_label(source).rect().center();
        let row = h.get_by_label(folder).rect().center();
        let header = h
            .query_all_by_label("Name")
            .map(|n| n.rect().center())
            .min_by_key(|pos| (pos.x - row.x).abs() as i32)
            .unwrap();
        h.hover_at(start);
        h.drag_at(start);
        h.run_steps(2);
        h.hover_at(header);
        h.run_steps(3);
        let panel = drop_outline(&h, row);
        h.hover_at(row);
        h.run_steps(2);
        assert!(drop_outline(&h, row).height() < panel.height());
        let inside = panel.shrink(5.0);
        for point in [
            inside.left_center(),
            inside.right_center(),
            inside.center_top(),
            inside.center_bottom(),
        ] {
            h.hover_at(point);
            h.run_steps(2);
            assert_eq!(drop_outline(&h, row), panel);
        }
        // Release over a folder row on upload and in the outer padding on download.
        let edge = egui::pos2(
            if side == Side::Remote {
                inside.left()
            } else {
                panel.right() + 3.0
            },
            row.y,
        );
        h.hover_at(edge);
        h.run_steps(2);
        assert_eq!(drop_outline(&h, row), panel);
        h.drop_at(edge);
        h.run_steps(3);
        wait(&mut h, "edge copy", |app| {
            app.tab
                .transfers
                .queue()
                .items
                .iter()
                .any(|item| path::file_name(&item.remote) == source && item.state == State::Done)
        });
        if side == Side::Remote {
            wait(&mut h, "refreshed upload listing", |app| {
                app.tab.remote.row(source).is_some()
            });
            assert_eq!(fs::read(served.join(source)).unwrap(), b"upload");
            h.state_mut().list_local(&local.join("full"));
            h.state_mut().remote_action(Action::Open("remote-0".into()));
            wait(&mut h, "download source", |app| {
                app.tab.remote.row("download.txt").is_some()
            });
        } else {
            assert_eq!(
                fs::read(local.join("full/download.txt")).unwrap(),
                b"download"
            );
        }
    }
}

#[test]
fn folder_drop_copy_and_remote_move() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    let (local, served) = (root.path().join("local"), root.path().join("served"));
    fill(&local, &served);
    fs::write(served.join("upload/deploy.sh"), "keep").unwrap();
    let server = TestServer::start(&served, &root.path().join("known_hosts"));
    let mut h = harness(true);
    h.state_mut().list_local(&local);
    connect(&mut h, &server);

    drag_entry(&mut h, "site", "upload");
    drag_entry(&mut h, "deploy.sh", "photos");
    wait(&mut h, "folder transfers", |app| {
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
    assert_eq!(
        fs::read(local.join("photos/deploy.sh")).unwrap(),
        b"#!/bin/sh\n"
    );
    assert!(local.join("site/index.html").exists());
    assert!(served.join("deploy.sh").exists());
    assert!(!local.join("deploy.sh").exists());
    assert!(!served.join("site").exists());

    drag_entry(&mut h, "deploy.sh", "upload");
    wait(&mut h, "move conflict", |app| {
        !app.tab.move_conflicts.is_empty()
    });
    h.run_steps(3);
    assert!(h.query_by_label("The file already exists").is_some());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().tab.move_conflicts.is_empty());
    assert_eq!(fs::read(served.join("upload/deploy.sh")).unwrap(), b"keep");
    assert!(served.join("deploy.sh").exists());
    drag_entry(&mut h, "deploy.sh", "logs");
    drag_entry(&mut h, "public_html", "logs");
    wait(&mut h, "remote moves", |app| {
        app.tab.remote.row("deploy.sh").is_none() && app.tab.remote.row("public_html").is_none()
    });
    assert_eq!(
        fs::read(served.join("logs/deploy.sh")).unwrap(),
        b"#!/bin/sh\n"
    );
    assert_eq!(
        fs::read(served.join("logs/public_html/index.php")).unwrap(),
        b"<?php"
    );
    assert!(!served.join("deploy.sh").exists());
    assert!(!served.join("public_html").exists());
    assert_eq!(h.state().tab.remote.path, "/");

    // The rest of the opposite pane still targets the current directory.
    h.run_steps(4);
    let start = h.get_by_label("notes.md").rect().center();
    let blank = h.get_by_label("database.sql.gz").rect().center() + egui::vec2(0.0, 32.0);
    drag(&mut h, start, blank);
    assert!(
        h.state()
            .tab
            .transfers
            .queue()
            .items
            .iter()
            .any(|i| i.remote == "/notes.md")
    );
    wait(&mut h, "upload to current directory", |app| {
        app.tab.remote.row("notes.md").is_some()
    });
    assert_eq!(fs::read(served.join("notes.md")).unwrap(), b"# Notes\n");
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
fn site_manager_context_menu_targets_clicked_site() {
    let mut h = harness(true);
    let target = Site {
        name: "Backup".into(),
        host: "backup.example.com".into(),
        logon: Logon::AskPassword,
        ..Site::default()
    };
    let id = target.id.clone();
    let row = "Backup\nbackup.example.com";
    h.state_mut().sites = vec![Site::default(), target];
    h.state_mut().open_site_manager(None);
    h.run_steps(5);
    h.get_by_label(row).click_secondary();
    h.run_steps(3);
    h.get_by_label("Delete").click();
    h.run_steps(3);
    assert!(h.query_by_label("Delete site?").is_some());
    assert!(h.query_by_label("New site\nno host").is_some());
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(h.state().sites.len(), 2);
    h.get_by_label("New site\nno host").click_secondary();
    h.run_steps(3);
    h.get_by_label("Delete").click();
    h.run_steps(3);
    h.get_by_label("Delete site").click();
    h.run_steps(3);
    assert_eq!(h.state().sites.len(), 1);
    assert_eq!(h.state().sites[0].id, id);
    assert!(h.query_by_label("New site\nno host").is_none());
    h.get_by_label("Close").click();
    h.run_steps(3);
    h.state_mut().open_site_manager(None);
    h.run_steps(5);
    h.get_by_label(row).click_secondary();
    h.run_steps(3);
    // The menu item is above the dialog's Connect button.
    assert_eq!(h.query_all_by_label("Connect").count(), 2);
    h.query_all_by_label("Connect")
        .min_by_key(|node| node.rect().top() as i32)
        .unwrap()
        .click();
    h.run_steps(4);
    assert!(h.state().site_manager.is_none());
    assert_eq!(h.state().tab.site.as_ref().unwrap().id, id);
    assert!(matches!(h.state().dialog, Some(Dialog::Secret { .. })));
}

fn type_host(h: &mut Harness<'_, App>, host: &str) {
    let pos = h.get_by_label("Host:").rect().right_center() + egui::vec2(115.0, 0.0);
    h.hover_at(pos);
    h.drag_at(pos);
    h.drop_at(pos);
    h.run_steps(3);
    h.event(egui::Event::Text(host.into()));
    h.run_steps(2);
}

#[test]
fn site_manager_unlock_cancel_preserves_edits() {
    let mut h = harness(true);
    let temp = tempfile::tempdir().unwrap();
    let paths = Paths {
        config_dir: temp.path().into(),
        data_dir: temp.path().into(),
    };
    let key = crate::secrets::Key::derive("test master", None).unwrap();
    h.state_mut()
        .vault
        .save(Some(&paths), &[], &Default::default(), Some(key))
        .unwrap();
    h.state_mut().vault = Vault::new(config::load_sites(&paths).unwrap().security, None);
    h.state_mut().paths = Some(paths.clone());
    h.state_mut().open_site_manager(None);
    h.run_steps(6);
    h.get_by_label("New site").click();
    h.run_steps(3);
    type_host(&mut h, "draft.invalid");
    h.run_steps(8);
    assert!(h.state().master.is_none());
    h.key_press(egui::Key::Tab);
    h.run_steps(8);
    h.get_by_label("Cancel").click();
    h.run_steps(8);
    assert!(h.state().master.is_none());
    assert!(config::load_sites(&paths).unwrap().sites.is_empty());
    h.get_by_label("Retry").click();
    h.run_steps(4);
    h.event(egui::Event::Text("test master".into()));
    h.run_steps(2);
    h.get_by_label("Unlock").click();
    h.run_steps(3);
    wait(&mut h, "unlock and retry save", |app| app.master.is_none());
    assert!(h.state().site_manager.is_some());
    assert_eq!(
        config::load_sites(&paths).unwrap().sites[0].host,
        "draft.invalid"
    );
    h.run_steps(5);
    let duplicate = h.get_by_label("New site").rect().right_center() + egui::vec2(15.0, 0.0);
    h.hover_at(duplicate);
    h.drag_at(duplicate);
    h.drop_at(duplicate);
    h.run_steps(2);
    assert!(h.state().master.is_none());
    let sites = config::load_sites(&paths).unwrap().sites;
    assert_eq!(sites.len(), 2);
    assert_ne!(sites[0].id, sites[1].id);
    assert_eq!(sites[1].host, "draft.invalid");
}

#[test]
fn site_manager_saves_without_host_on_focus_change() {
    let mut h = harness(true);
    let temp = tempfile::tempdir().unwrap();
    let paths = Paths {
        config_dir: temp.path().into(),
        data_dir: temp.path().into(),
    };
    h.state_mut().paths = Some(paths.clone());
    h.state_mut().open_site_manager(None);
    h.run_steps(6);
    h.get_by_label("New site").click();
    h.run_steps(4);
    let name = h.get_by_label("Name:").rect().right_center() + egui::vec2(200.0, 0.0);
    h.hover_at(name);
    h.drag_at(name);
    h.drop_at(name);
    h.run_steps(3);
    h.event(egui::Event::Text(" draft".into()));
    h.run_steps(10);
    assert!(h.state().sites.is_empty());

    type_host(&mut h, "later.invalid");
    h.run_steps(10);
    let sites = config::load_sites(&paths).unwrap().sites;
    assert_eq!(sites[0].name, "New site draft");
    assert!(sites[0].host.is_empty());
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(
        config::load_sites(&paths).unwrap().sites[0].host,
        "later.invalid"
    );
}

#[test]
fn site_manager_autosave_and_retry() {
    let _guard = LOCK.lock().unwrap();
    let mut h = harness_with_step(true, 0.05);
    let temp = tempfile::tempdir().unwrap();
    let paths = Paths {
        config_dir: temp.path().into(),
        data_dir: temp.path().into(),
    };
    h.state_mut().paths = Some(paths.clone());
    h.state_mut().open_site_manager(None);
    h.run_steps(8);
    h.get_by_label("New site").click();
    h.run_steps(4);
    type_host(&mut h, "one.invalid");
    h.run_steps(10);
    assert!(h.state().sites.is_empty());
    h.event(egui::Event::Text("a".into()));
    h.run_steps(50);
    assert!(h.state().sites.is_empty());
    assert!(!paths.config_dir.join("sites.toml").exists());
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(
        config::load_sites(&paths).unwrap().sites[0].host,
        "one.invalida"
    );
    assert!(h.query_by_label("Saved").is_some());
    save(&mut h, "site-manager-saved");

    h.get_by_label("New site").click();
    h.run_steps(4);
    type_host(&mut h, "two.invalid");
    h.get_by_label("New site\none.invalida").click();
    h.run_steps(4);
    assert_eq!(config::load_sites(&paths).unwrap().sites.len(), 2);

    h.state_mut().paths.as_mut().unwrap().config_dir = temp.path().join("sites.toml");
    h.get_by_label("New site").click();
    h.run_steps(4);
    type_host(&mut h, "three.invalid");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.query_by_label("Save failed").is_some());
    assert_eq!(h.state().sites.len(), 2);
    h.state_mut().paths = Some(paths.clone());
    h.get_by_label("Retry").click();
    h.run_steps(4);
    assert_eq!(config::load_sites(&paths).unwrap().sites.len(), 3);
    h.get_by_label("New site").click();
    h.run_steps(4);
    type_host(&mut h, "four.invalid");
    h.input_mut()
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    h.run_steps(2);
    assert_eq!(config::load_sites(&paths).unwrap().sites.len(), 4);
}

fn scrolled_site_manager() -> (Harness<'static, App>, egui::Pos2) {
    let mut h = harness(true);
    let sites: Vec<_> = (0..30)
        .map(|i| Site {
            name: format!("Server {i}"),
            ..Site::default()
        })
        .collect();
    h.state_mut().sites = sites;
    h.state_mut().open_site_manager(None);
    h.run_steps(5);
    let first = "Server 0\nno host";
    let start = h.get_by_label(first).rect().center();
    h.hover_at(start);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        phase: egui::TouchPhase::Move,
        delta: egui::vec2(0.0, -800.0),
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(20);
    assert!(
        h.query_by_label(first)
            .is_none_or(|node| node.rect().center().y < start.y)
    );
    (h, start)
}

#[test]
fn site_manager_scroll_is_session_only() {
    let (mut h, start) = scrolled_site_manager();
    let row = "Server 20\nno host";
    let scrolled_y = h.get_by_label(row).rect().center().y;
    h.get_by_label("Close").click();
    h.run_steps(5);
    assert!(h.state().site_manager.is_none());
    h.state_mut().open_site_manager(None);
    h.run_steps(5);
    assert_eq!(h.get_by_label(row).rect().center().y, scrolled_y);

    h.key_press(egui::Key::Escape);
    h.run_steps(5);
    let mut saved = SavedMemory(None);
    h.ctx.memory(|m| eframe::set_value(&mut saved, "egui", m));
    let mut restarted = harness(true);
    restarted.state_mut().sites = h.state().sites.clone();
    restarted
        .ctx
        .memory_mut(|m| *m = eframe::get_value(&saved, "egui").unwrap());
    theme::install(&restarted.ctx, restarted.state().settings.font_size);
    restarted.state_mut().open_site_manager(None);
    restarted.run_steps(5);
    assert_eq!(
        restarted
            .get_by_label("Server 0\nno host")
            .rect()
            .center()
            .y,
        start.y
    );
}

#[test]
fn site_manager_new_site_goes_first() {
    use egui_kittest::kittest::NodeT;
    let (mut h, start) = scrolled_site_manager();
    let sites = h.state().sites.clone();
    h.get_by_label("New site").click();
    h.run_steps(4);
    assert_eq!(
        h.get_by_label("New site\nno host").rect().center().y,
        start.y
    );
    assert!(
        h.query_all_by_value("New site")
            .any(|node| node.accesskit_node().role() == egui::accesskit::Role::TextInput)
    );
    assert_eq!(h.state().sites.len(), 30);
    type_host(&mut h, "new.example.com");
    h.key_press(egui::Key::Tab);
    h.run_steps(6);
    assert!(h.state().site_manager.is_some());
    assert_eq!(h.state().sites[0].name, "New site");
    assert_eq!(&h.state().sites[1..], sites);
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
    request(&harness.ctx, MenuAction::Settings);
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

    request(&harness.ctx, MenuAction::Settings);
    harness.run_steps(3);
    assert!(harness.state().settings_open);
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);
    assert!(!harness.state().settings_open);
}

#[test]
fn settings_speed_limits() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = harness(true);
    request(&h.ctx, MenuAction::Settings);
    h.run_steps(5);
    assert!(h.query_by_label("Speed limits").is_some());
    let set_limit = |h: &mut Harness<'_, App>, label: &str, value: &str| {
        h.get_by_label(label).click();
        h.run_steps(3);
        h.event(egui::Event::Text(value.into()));
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
    };
    set_limit(&mut h, "Downloads", "2048");
    set_limit(&mut h, "Uploads", "512");
    save(&mut h, "speed-limits");
    let mut saved = SavedMemory(None);
    eframe::App::save(h.state_mut(), &mut saved);
    let restored: Settings = eframe::get_value(&saved, "settings").unwrap();
    assert_eq!((restored.limit_down, restored.limit_up), (2048, 512));
    set_limit(&mut h, "Downloads", "0");
    set_limit(&mut h, "Uploads", "0");
    assert_eq!(h.state().settings.limit_down, 0);
    assert_eq!(h.state().settings.limit_up, 0);
    h.set_size(egui::vec2(760.0, 480.0));
    h.state_mut().settings.font_size = 15.0;
    theme::set_font_size(&h.ctx, 15.0);
    h.run_steps(5);
    save(&mut h, "speed-limits-small");
    assert!(h.get_by_label("Enable master password").rect().bottom() <= 480.0);
}

#[test]
fn settings_font_size_updates_all_panels() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = harness(true);
    let dir = tempfile::tempdir().unwrap();
    let (local, served) = (dir.path().join("local"), dir.path().join("served"));
    fill(&local, &served);
    h.state_mut().list_local(&local);
    h.state_mut()
        .tab
        .remote
        .set_listing("/".into(), local::list(&served).unwrap());
    h.state_mut().log(LogKind::Status, "Font size test".into());
    h.run_steps(5);
    let widths = |h: &Harness<'_, App>| {
        [
            "photos",
            "public_html",
            "Font size test",
            "No transfers. Drag files between the sides, or double-click a file.",
        ]
        .map(|label| h.get_by_label(label).rect().width())
    };
    let normal = widths(&h);
    request(&h.ctx, MenuAction::Settings);
    h.run_steps(5);
    h.get_by_value("13.5 pt (default)").click();
    save(&mut h, "font-options");
    for label in [
        "12 pt",
        "12.5 pt",
        "13 pt",
        "13.5 pt (default)",
        "14 pt",
        "14.5 pt",
        "15 pt",
    ] {
        assert!(h.query_by_label(label).is_some(), "{label}");
    }
    h.get_by_label("12 pt").click();
    h.run_steps(6);
    let small = widths(&h);
    h.get_by_value("12 pt").click();
    h.run_steps(4);
    h.get_by_label("15 pt").click();
    h.run_steps(6);
    let large = widths(&h);
    for i in 0..4 {
        assert!(
            small[i] < normal[i] && normal[i] < large[i],
            "{small:?} {normal:?} {large:?}"
        );
    }
    for mode in [egui::Theme::Light, egui::Theme::Dark] {
        let style = h.ctx.style_of(mode);
        assert_eq!(egui::TextStyle::Body.resolve(&style).size, 15.0);
        assert_eq!(egui::TextStyle::Monospace.resolve(&style).size, 15.0);
    }
    h.get_by_value("21.5 pt (default)").click();
    h.run_steps(4);
    h.get_by_label("17.5 pt").click();
    h.run_steps(4);
    h.key_press(egui::Key::Escape);
    save(&mut h, "font-large");
    let spacing =
        h.get_by_label("site").rect().center().y - h.get_by_label("photos").rect().center().y;
    assert!((spacing - 17.5).abs() < 1.0, "{spacing}");
    let mut saved = SavedMemory(None);
    eframe::App::save(h.state_mut(), &mut saved);
    let restored: Settings = eframe::get_value(&saved, "settings").unwrap();
    assert_eq!(restored.font_size, 15.0);
}

#[test]
fn settings_row_height_updates_all_panels() {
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
    let app = harness.state_mut();
    app.log(LogKind::Status, "First message".into());
    app.log(LogKind::Status, "Second message".into());
    app.tab.transfers.add(
        "test",
        ["first.txt", "second.txt"]
            .map(|name| NewItem {
                direction: Direction::Upload,
                local: name.into(),
                remote: format!("/{name}"),
                is_dir: false,
                size: 100,
            })
            .into(),
    );
    harness.run_steps(4);
    let check_rows = |h: &Harness<'_, App>, expected: f32| {
        for (first, second) in [
            ("First message", "Second message"),
            ("photos", "site"),
            ("logs", "public_html"),
            ("first.txt", "second.txt"),
        ] {
            let pitch =
                h.get_by_label(second).rect().center().y - h.get_by_label(first).rect().center().y;
            assert!(
                (pitch - expected).abs() < 1.0,
                "{first}: {pitch} vs {expected}"
            );
        }
    };
    check_rows(&harness, 21.5);
    request(&harness.ctx, MenuAction::Settings);
    harness.run_steps(4);
    harness.get_by_value("21.5 pt (default)").click();
    save(&mut harness, "row-height");
    assert!(harness.query_by_label("29.5 pt").is_none());
    for (label, expected, image) in [
        ("27.5 pt", 27.5, "row-max"),
        ("19.5 pt", 19.5, "row-small"),
        ("17.5 pt", 17.5, "row-min"),
    ] {
        harness.get_by_label(label).click();
        save(&mut harness, image);
        check_rows(&harness, expected);
        if label != "17.5 pt" {
            harness.get_by_value(label).click();
            harness.run_steps(4);
        }
    }
    let mut saved = SavedMemory(None);
    eframe::App::save(harness.state_mut(), &mut saved);
    let restored: Settings = eframe::get_value(&saved, "settings").unwrap();
    assert_eq!(restored.row_padding, -2);

    for size in [12.0, 15.0] {
        harness.state_mut().settings.font_size = size;
        theme::set_font_size(&harness.ctx, size);
        for padding in ROW_PADDING {
            harness.state_mut().settings.row_padding = padding;
            harness.run_steps(4);
            check_rows(&harness, panel_row_height(padding));
        }
    }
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

    harness.get_by_label("Close").click();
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
    theme::install(&restored.ctx, restored.state().settings.font_size);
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
fn panel_heights_survive_restart() {
    let rect = |h: &Harness<'_, App>, id: &str| {
        egui::PanelState::load(&h.ctx, egui::Id::new(id))
            .unwrap()
            .outer_rect
    };
    let heights = |h: &Harness<'_, App>| (rect(h, "log").height(), rect(h, "queue").height());
    let mut h = harness(true);
    h.run_steps(6);
    assert_eq!(heights(&h), (120.0, 200.0));
    let log = rect(&h, "log").center_bottom();
    drag(&mut h, log, log + egui::vec2(0.0, 50.0));
    // Avoid the intersection with the vertical file-pane divider.
    let queue = rect(&h, "queue").center_top() + egui::vec2(150.0, 0.0);
    drag(&mut h, queue, queue - egui::vec2(0.0, 80.0));
    let resized = heights(&h);
    assert_eq!(resized, (170.0, 280.0));

    h.state_mut().settings.show_log = false;
    h.run_steps(3);
    let mut saved = SavedMemory(None);
    eframe::App::save(h.state_mut(), &mut saved);
    let mut restored = harness(true);
    restored.run_steps(3);
    restored.state_mut().settings = eframe::get_value(&saved, "settings").unwrap();
    assert!(!restored.state().settings.show_log);
    restored.run_steps(3);
    assert_eq!(rect(&restored, "queue").height(), resized.1);
    restored.state_mut().settings.show_log = true;
    restored.run_steps(4);
    assert_eq!(heights(&restored), resized);
    restored.set_size(egui::vec2(1280.0, 480.0));
    restored.run_steps(4);
    restored.set_size(egui::vec2(1280.0, 800.0));
    restored.run_steps(4);
    assert_eq!(heights(&restored), resized);

    // A large queue can be temporarily clipped during startup.
    restored.set_size(egui::vec2(1920.0, 1000.0));
    restored.run_steps(4);
    let queue = rect(&restored, "queue").center_top() + egui::vec2(150.0, 0.0);
    drag(&mut restored, queue, queue - egui::vec2(0.0, 310.0));
    assert_eq!(heights(&restored), (170.0, 590.0));
    eframe::App::save(restored.state_mut(), &mut saved);
    let mut small = harness(true);
    small.state_mut().settings = eframe::get_value(&saved, "settings").unwrap();
    small.run_steps(5);
    assert!(heights(&small).1 < 590.0);
    small.set_size(egui::vec2(1920.0, 1000.0));
    small.run_steps(5);
    assert_eq!(heights(&small), (170.0, 590.0));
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
    request(&harness.ctx, MenuAction::Equalize);
    harness.run_steps(3);
    assert_eq!(panel(&harness.ctx).width(), 410.0);
}

#[test]
fn transfer_menu_sets_default_conflict_policy() {
    let mut h = harness(true);
    assert!(h.query_by_label("If the file exists").is_none());
    request(&h.ctx, MenuAction::Policy(Exists::Rename));
    h.run_steps(3);
    assert_eq!(h.state().tab.transfers.queue().policy, Exists::Rename);
    let mut saved = SavedMemory(None);
    eframe::App::save(h.state_mut(), &mut saved);
    let restored: Settings = eframe::get_value(&saved, "settings").unwrap();
    assert_eq!(restored.exists, Exists::Rename);
}

#[test]
fn tab_close_button_targets_active_and_background_tabs() {
    let mut h = harness(true);
    for name in ["First", "Second", "Third"] {
        if name != "First" {
            h.state_mut().new_tab();
        }
        h.state_mut().tab.site = Some(Site {
            name: name.into(),
            ..Site::default()
        });
    }
    h.run_steps(5);
    let click = |h: &mut Harness<'_, App>, pos| {
        h.hover_at(pos);
        h.drag_at(pos);
        h.drop_at(pos);
        h.run_steps(4);
    };
    let close = |h: &mut Harness<'_, App>, name: &str| {
        let pos = h.get_by_label(name).rect().right_center() + egui::vec2(16.0, 0.0);
        click(h, pos);
    };
    close(&mut h, "Second");
    assert_eq!(h.state().tabs.len(), 2);
    assert_eq!(h.state().tab.title(), "Third");
    let first = h.get_by_label("First").rect().center();
    click(&mut h, first);
    assert_eq!(h.state().tab.title(), "First");
    close(&mut h, "First");
    assert_eq!(h.state().tabs.len(), 1);
    assert_eq!(h.state().tab.title(), "Third");
    close(&mut h, "Third");
    assert_eq!(h.state().tab.title(), "New tab");
}

#[test]
fn saved_sites_are_on_the_toolbar_only() {
    let mut h = harness(true);
    h.state_mut().sites.push(Site {
        name: "Test server".into(),
        host: "test.invalid".into(),
        ..Site::default()
    });
    h.run_steps(4);
    assert!(h.query_by_label("Test server").is_none());
    let arrow = h.get_by_label("Site Manager").rect().right_center() + egui::vec2(14.0, 0.0);
    h.hover_at(arrow);
    h.drag_at(arrow);
    h.drop_at(arrow);
    h.run_steps(4);
    assert!(h.query_by_label("Test server").is_some());
}

#[test]
fn native_menu_replaces_window_menu() {
    let mut h = harness(true);
    h.run_steps(3);
    for label in ["File", "Transfer", "Bookmarks", "View"] {
        assert!(h.query_by_label(label).is_none());
    }
    let toolbar =
        egui::containers::panel::PanelState::load(&h.ctx, egui::Id::new("toolbar")).unwrap();
    assert_eq!(toolbar.outer_rect.top(), h.ctx.content_rect().top());
    request(&h.ctx, MenuAction::NewTab);
    h.run_steps(3);
    assert_eq!(h.state().tabs.len(), 2);
    request(&h.ctx, MenuAction::Settings);
    h.run_steps(3);
    request(&h.ctx, MenuAction::CloseSettings);
    h.run_steps(3);
    assert!(!h.state().settings_open);
    assert_eq!(h.state().tabs.len(), 2);
    request(&h.ctx, MenuAction::CloseTab);
    h.run_steps(3);
    assert_eq!(h.state().tabs.len(), 1);
}

#[test]
fn native_menu_tracks_bookmarks_and_view_settings() {
    let mut h = harness(true);
    h.state_mut().bookmarks = vec![
        config::Bookmark {
            name: "Private".into(),
            site: "other".into(),
            ..Default::default()
        },
        config::Bookmark {
            name: "Shared".into(),
            ..Default::default()
        },
    ];
    let initial = h.state().menu_state(&h.ctx);
    assert_eq!(initial.bookmarks, vec![(1, "Shared".into())]);
    request(&h.ctx, MenuAction::Remove(1));
    request(&h.ctx, MenuAction::MessageLog);
    request(&h.ctx, MenuAction::Compare);
    h.run_steps(3);
    let updated = h.state().menu_state(&h.ctx);
    assert!(updated.bookmarks.is_empty());
    assert_eq!(h.state().bookmarks[0].name, "Private");
    assert_ne!(updated.log, initial.log);
    assert_ne!(updated.compare, initial.compare);
    request(&h.ctx, MenuAction::SiteManager);
    h.run_steps(3);
    assert!(h.state().menu_state(&h.ctx).blocked);
    request(&h.ctx, MenuAction::NewTab);
    h.run_steps(3);
    assert_eq!(h.state().tabs.len(), 1);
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

    fs::write(served.join("notes 1.md"), "existing").unwrap();
    fs::write(local.join("notes.md"), "updated").unwrap();
    harness
        .state_mut()
        .local_action(Action::Transfer(vec!["notes.md".into()]));
    wait(&mut harness, "the FTPS conflict", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .iter()
            .any(|item| matches!(item.state, State::Asking(_)))
    });
    harness.run_steps(4);
    harness.get_by_label("Rename").click();
    harness.run_steps(2);
    harness.get_by_label("OK").click();
    wait(&mut harness, "the numbered upload", |app| {
        app.tab.remote.row("notes 2.md").is_some()
    });
    assert_eq!(
        fs::read_to_string(served.join("notes.md")).unwrap(),
        "# Notes\n"
    );
    assert_eq!(
        fs::read_to_string(served.join("notes 1.md")).unwrap(),
        "existing"
    );
    assert_eq!(
        fs::read_to_string(served.join("notes 2.md")).unwrap(),
        "updated"
    );

    fs::create_dir(served.join("public_html/assets")).unwrap();
    fs::write(served.join("public_html/assets/main.css"), "body {}").unwrap();
    let start = harness.state().log.len();
    harness
        .state_mut()
        .delete(Side::Remote, &["public_html".into(), "notes.md".into()]);
    wait(&mut harness, "recursive FTPS deletion", |app| {
        app.tab.remote.row("public_html").is_none() && app.tab.remote.row("notes.md").is_none()
    });
    let lines = &harness.state().log[start..];
    let deleted: Vec<_> = lines
        .iter()
        .filter(|line| line.kind == LogKind::Response && line.text.starts_with("Deleted "))
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(
        deleted,
        ["Deleted /public_html/assets", "Deleted /public_html"]
    );
    assert!(!lines.iter().any(|line| {
        ["main.css", "index.php", "notes.md"]
            .iter()
            .any(|name| line.text.contains(name))
    }));
    assert!(!served.join("public_html").exists());
    assert!(!served.join("notes.md").exists());

    // The listing still contains this directory, but the server no longer has it.
    fs::remove_dir(served.join("logs")).unwrap();
    harness
        .state_mut()
        .delete(Side::Remote, &["missing.txt".into(), "logs".into()]);
    wait(&mut harness, "file and directory deletion errors", |app| {
        ["/missing.txt", "/logs"].iter().all(|path| {
            app.log[start..]
                .iter()
                .any(|line| line.kind == LogKind::Error && line.text.contains(path))
        })
    });
    assert!(
        !harness.state().log[start..]
            .iter()
            .any(|line| line.text == "Deleted /logs")
    );
    if out_dir().is_some() {
        let divider = egui::PanelState::load(&harness.ctx, "log".into())
            .unwrap()
            .outer_rect
            .center_bottom();
        drag(&mut harness, divider, divider + egui::vec2(0.0, 110.0));
        save(&mut harness, "ftps-deletion-log");
    }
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
    fs::create_dir_all(served.join("backups/target")).unwrap();
    fs::write(served.join("backups/target/keep"), "keep").unwrap();
    harness.state_mut().remote_action(Action::Refresh);
    wait(&mut harness, "S3 destination", |app| {
        app.tab.remote.row("target").is_some()
    });
    harness
        .state_mut()
        .remote_action(Action::Move(vec!["site".into()], "target".into()));
    wait(&mut harness, "S3 folder move", |app| {
        app.tab.remote.row("site").is_none()
            || app.log.iter().any(|line| line.kind == LogKind::Error)
    });
    assert_eq!(
        fs::read(served.join("backups/target/site/index.html")).unwrap(),
        b"<h1>hi</h1>"
    );
    assert!(!served.join("backups/site/index.html").exists());
    let _ = fs::remove_dir_all(&dir);
}

fn assert_opened(expected: &[&Path]) {
    let command = edit::OPENED.lock().unwrap().pop().unwrap();
    assert_eq!(command.get_program(), "/usr/bin/open");
    assert_eq!(
        command.get_args().map(Path::new).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn settings_remote_editor() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let old = SavedMemory(Some("(parallel:4)".into()));
    let settings: Settings = eframe::get_value(&old, "settings").unwrap();
    assert_eq!(settings.parallel, 4);
    assert!(settings.remote_editor.is_none());
    let mut h = harness(true);
    request(&h.ctx, MenuAction::Settings);
    h.run_steps(5);
    assert!(h.query_by_label("TextEdit (default)").is_some());
    let page = Path::new("/tmp/test page.html");
    h.state_mut().open_file(page, Side::Remote);
    assert_opened(&[Path::new("-e"), page]);
    let editor = Path::new("/Applications/My Editor.app");
    h.state_mut().settings.remote_editor = Some(editor.into());
    h.run_steps(3);
    assert!(h.query_by_label("My Editor").is_some());
    let mut saved = SavedMemory(None);
    eframe::App::save(h.state_mut(), &mut saved);
    let restored: Settings = eframe::get_value(&saved, "settings").unwrap();
    assert_eq!(restored.remote_editor.as_deref(), Some(editor));
    h.state_mut().open_file(page, Side::Remote);
    assert_opened(&[Path::new("-a"), editor, page]);
    h.state_mut().open_file(page, Side::Local);
    assert_opened(&[page]);
    h.get_by_label("Reset").click();
    h.run_steps(3);
    assert!(h.state().settings.remote_editor.is_none());
    assert!(h.query_by_label("TextEdit (default)").is_some());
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
        edit::OPENED.lock().unwrap().iter().any(|command| {
            command
                .get_args()
                .last()
                .is_some_and(|p| Path::new(p).ends_with("deploy.sh"))
        })
    });
    let copy = harness.state().tab.edits[0].local.clone();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "#!/bin/sh\n");
    assert_opened(&[Path::new("-e"), &copy]);
    let editor = Path::new("/Applications/My Editor.app");
    harness.state_mut().settings.remote_editor = Some(editor.into());
    let reopen = |h: &mut Harness<'_, App>| {
        h.state_mut()
            .remote_action(Action::Edit("deploy.sh".into()));
        h.run_steps(3);
        assert!(h.query_by_label("File already being edited").is_some());
        assert!(h.query_by_label("Reopen local file").is_some());
        assert!(edit::OPENED.lock().unwrap().is_empty());
    };
    let download = |h: &mut Harness<'_, App>| {
        reopen(h);
        h.get_by_label("Discard local copy and download again")
            .click();
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(3);
    };
    fs::write(served.join("deploy.sh"), "server changes").unwrap();
    reopen(&mut harness);
    harness
        .get_by_label("Discard local copy and download again")
        .click();
    harness.run_steps(2);
    harness.get_by_label("Cancel").click();
    harness.run_steps(3);
    assert!(harness.state().dialog.is_none());
    assert!(edit::OPENED.lock().unwrap().is_empty());
    reopen(&mut harness);
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);
    assert!(harness.state().dialog.is_none());
    reopen(&mut harness);
    harness.get_by_label("OK").click();
    harness.run_steps(3);
    assert_opened(&[Path::new("-a"), editor, &copy]);
    assert_eq!(fs::read_to_string(&copy).unwrap(), "#!/bin/sh\n");
    download(&mut harness);
    wait(&mut harness, "the new server copy", |_| {
        !edit::OPENED.lock().unwrap().is_empty()
    });
    assert!(!copy.exists());
    let copy = harness.state().tab.edits[0].local.clone();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "server changes");
    assert_opened(&[Path::new("-a"), editor, &copy]);
    assert_eq!(harness.state().tab.edits.len(), 1);
    harness.run_steps(4);
    assert!(harness.state().dialog.is_none());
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

    wait(&mut harness, "the upload to finish", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .last()
            .is_some_and(|item| item.state == State::Done)
    });
    harness.run_steps(3);
    fs::remove_file(served.join("deploy.sh")).unwrap();
    download(&mut harness);
    wait(&mut harness, "failed download", |app| {
        app.tab
            .transfers
            .queue()
            .items
            .last()
            .is_some_and(|item| matches!(item.state, State::Failed(_)))
    });
    harness.run_steps(4);
    assert_eq!(harness.state().tab.edits[0].local, copy);
    assert_eq!(
        fs::read_to_string(&copy).unwrap(),
        "#!/bin/sh\necho changed\n"
    );
    assert!(edit::OPENED.lock().unwrap().is_empty());
    fs::write(served.join("deploy.sh"), "updated after upload").unwrap();
    download(&mut harness);
    wait(&mut harness, "refresh after upload", |_| {
        !edit::OPENED.lock().unwrap().is_empty()
    });
    let copy = harness.state().tab.edits[0].local.clone();
    assert_opened(&[Path::new("-a"), editor, &copy]);
    assert_eq!(fs::read_to_string(&copy).unwrap(), "updated after upload");
    assert_eq!(harness.state().tab.edits.len(), 1);

    // Saving the tracked file before the new download is applied wins the race.
    harness.state_mut().reopen_edit("/deploy.sh", true);
    fs::write(&copy, "concurrent local change").unwrap();
    fs::File::open(&copy)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    wait(&mut harness, "the concurrent local edit", |app| {
        matches!(app.dialog, Some(Dialog::EditChanged { .. }))
    });
    assert_eq!(harness.state().tab.edits[0].local, copy);
    assert_eq!(
        fs::read_to_string(&copy).unwrap(),
        "concurrent local change"
    );
    assert!(edit::OPENED.lock().unwrap().is_empty());
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);
    assert!(harness.state().dialog.is_none());
    fs::write(&copy, "another edit").unwrap();
    wait(&mut harness, "editing after dismissal", |app| {
        matches!(app.dialog, Some(Dialog::EditChanged { .. }))
    });
    harness.get_by_label("Not now").click();
    harness.run_steps(3);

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
fn saved_password_connects_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        config_dir: dir.path().into(),
        data_dir: dir.path().into(),
    };
    let served = dir.path().join("served");
    fs::create_dir(&served).unwrap();
    fs::write(served.join("example.txt"), "example").unwrap();
    let server = TestServer::start(&served, &paths.known_hosts());
    let params = server.params();
    let mut h = harness(true);
    h.state_mut().paths = Some(paths.clone());
    h.state_mut().sites = vec![Site {
        host: params.host,
        port: params.port,
        user: params.username,
        ..Site::default()
    }];
    h.state_mut().open_site_manager(None);
    h.run_steps(5);
    h.query_all_by_role(egui::accesskit::Role::PasswordInput)
        .last()
        .unwrap()
        .click();
    h.run_steps(2);
    h.event(egui::Event::Text("test".into()));
    h.run_steps(2);
    h.get_by_label("Close").click();
    h.run_steps(3);
    assert!(h.state().site_manager.is_none());
    let file = config::load_sites(&paths).unwrap();
    let mut h = harness(true);
    h.state_mut().paths = Some(paths);
    h.state_mut().sites = file.sites;
    h.state_mut().vault = Vault::new(file.security, None);
    let site = h.state().sites[0].clone();
    assert!(
        h.state()
            .vault
            .read(&h.state().sites)
            .unwrap()
            .contains_key(&site.id)
    );
    let ctx = h.ctx.clone();
    h.state_mut().connect_site(&ctx, &site);
    assert!(h.state().master.is_none());
    wait(&mut h, "saved password login", |app| {
        app.tab.remote.row("example.txt").is_some()
    });
    h.state_mut().disconnect();
}

#[test]
fn master_password_unlocks_once_per_session() {
    let mut h = harness(true);
    let site = Site {
        host: "example.invalid".into(),
        logon: Logon::AskPassword,
        ..Site::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        config_dir: dir.path().into(),
        data_dir: dir.path().into(),
    };
    h.state_mut().paths = Some(paths.clone());
    h.state_mut().sites = vec![site.clone()];
    assert!(h.state().vault.salt().is_none());
    request(&h.ctx, MenuAction::Settings);
    h.run_steps(5);
    h.get_by_label("Enable master password").click();
    h.run_steps(5);
    h.event(egui::Event::Text("test master".into()));
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    h.event(egui::Event::Text("test master".into()));
    h.run_steps(2);
    h.get_by_label("Enable").click();
    h.run_steps(3);
    wait(&mut h, "enable master password", |app| app.master.is_none());
    assert!(h.state().vault.salt().is_some());
    assert!(!h.state().vault.locked());
    let mut memory = SavedMemory(None);
    h.ctx.memory(|m| eframe::set_value(&mut memory, "egui", m));
    assert!(!memory.0.unwrap().contains("test master"));
    let file = config::load_sites(&paths).unwrap();
    let mut h = harness(true);
    h.state_mut().paths = Some(paths);
    h.state_mut().sites = file.sites;
    h.state_mut().vault = Vault::new(file.security, None);
    h.state_mut().open_site_manager(None);
    h.run_steps(5);
    assert!(h.state().master.is_none());
    h.get_by_label("Connect").click();
    h.run_steps(4);
    h.get_by_label("Cancel").click();
    h.run_steps(5);
    assert!(h.state().site_manager.is_some());
    assert!(h.state().tab.site.is_none());
    assert!(h.state().vault.locked());
    h.get_by_label("Connect").click();
    h.run_steps(4);
    h.event(egui::Event::Text("test master".into()));
    h.run_steps(2);
    h.get_by_label("Unlock").click();
    h.run_steps(3);
    wait(&mut h, "unlock and resume connection", |app| {
        app.master.is_none()
    });
    assert!(!h.state().vault.locked());
    assert!(matches!(h.state().dialog, Some(Dialog::Secret { .. })));
    h.state_mut().dialog = None;
    let ctx = h.ctx.clone();
    h.state_mut().connect_site(&ctx, &site);
    assert!(h.state().master.is_none());
    assert!(matches!(h.state().dialog, Some(Dialog::Secret { .. })));

    h.state_mut().dialog = None;
    request(&h.ctx, MenuAction::Settings);
    h.run_steps(4);
    h.get_by_label("Enable master password").click();
    h.run_steps(4);
    h.get_by_label("Disable").click();
    h.run_steps(4);
    assert!(h.state().vault.salt().is_none());
    assert!(!h.state().vault.locked());
}

#[test]
fn eftipi_archive_round_trip() {
    use crate::secrets::{Key, Passwords, SiteArchive};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.eftipi");
    let first = Site {
        id: "first".into(),
        host: "archive.invalid".into(),
        user: "user".into(),
        remote_dir: "/one".into(),
        ..Site::default()
    };
    let second = Site {
        id: "second".into(),
        name: "İkinci".into(),
        remote_dir: "/two".into(),
        local_dir: "/tmp/test".into(),
        jump_host: "jump.invalid".into(),
        ..first.clone()
    };
    let mut source = harness(true);
    let app = source.state_mut();
    app.sites = vec![first.clone(), second.clone()];
    let mut passwords = Passwords::new();
    passwords.insert(first.id.clone(), String::from("old-secret").into());
    passwords.insert(second.id.clone(), String::from("second-secret").into());
    app.vault.save(None, &app.sites, &passwords, None).unwrap();
    app.prompt_export(path.clone());
    source.run_steps(4);
    source.event(egui::Event::Text("archive pass".into()));
    source.key_press(egui::Key::Tab);
    source.run_steps(3);
    source.event(egui::Event::Text("archive pass".into()));
    source.run_steps(2);
    source.get_by_label("Export").click();
    wait(&mut source, "site export", |app| app.master.is_none());
    let data = fs::read_to_string(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    for private in ["archive.invalid", "second-secret", "archive pass"] {
        assert!(!data.contains(private));
    }
    let archive = SiteArchive::read(&path).unwrap();
    assert!(
        archive
            .open(&Key::derive("wrong", Some(archive.salt())).unwrap())
            .is_err()
    );
    let mut damaged: serde_json::Value = serde_json::from_str(&data).unwrap();
    damaged["ciphertext"] = "AAAA".into();
    fs::write(&path, damaged.to_string()).unwrap();
    let key = Key::derive("archive pass", Some(archive.salt())).unwrap();
    assert!(SiteArchive::read(&path).unwrap().open(&key).is_err());
    fs::write(&path, "invalid").unwrap();
    assert!(SiteArchive::read(&path).is_err());

    let paths = Paths {
        config_dir: dir.path().into(),
        data_dir: dir.path().into(),
    };
    let mut target = harness(true);
    let app = target.state_mut();
    app.paths = Some(paths.clone());
    let local = Site {
        name: "Local".into(),
        ..first
    };
    app.sites = vec![local.clone()];
    let mut saved = Passwords::new();
    saved.insert(local.id.clone(), String::from("local-secret").into());
    app.vault
        .save(
            Some(&paths),
            &app.sites,
            &saved,
            Some(Key::derive("local pass", None).unwrap()),
        )
        .unwrap();
    let salt = app.vault.salt();
    let (again, secrets) = archive.open(&key).unwrap();
    let blocked = dir.path().join("blocked");
    fs::write(&blocked, "file").unwrap();
    app.paths.as_mut().unwrap().config_dir = blocked;
    assert!(app.merge_archive(again.clone(), secrets.clone()).is_err());
    assert_eq!(app.sites, std::slice::from_ref(&local));
    assert_eq!(config::load_sites(&paths).unwrap().sites, app.sites);
    app.paths = Some(paths.clone());
    app.prompt_import(archive);
    target.run_steps(4);
    target.event(egui::Event::Text("archive pass".into()));
    target.run_steps(2);
    target.get_by_label("Import").click();
    wait(&mut target, "site import", |app| app.master.is_none());
    let app = target.state_mut();
    assert_eq!(app.sites, [local, second]);
    app.merge_archive(again, secrets).unwrap();
    assert_eq!(app.sites.len(), 2);
    let disk = config::load_sites(&paths).unwrap();
    assert_eq!(disk.sites, app.sites);
    let mut vault = Vault::new(disk.security, None);
    assert_eq!(vault.salt(), salt);
    vault
        .unlock(&disk.sites, Key::derive("local pass", salt).unwrap())
        .unwrap();
    let restored = vault.read(&disk.sites).unwrap();
    assert!(restored["first"].as_str() == "local-secret");
    assert!(restored["second"].as_str() == "second-secret");
}

#[test]
fn site_manager_show_hide_and_copy_saved_secrets() {
    use egui_kittest::kittest::NodeT;
    let temp = tempfile::tempdir().unwrap();
    let paths = Paths {
        config_dir: temp.path().into(),
        data_dir: temp.path().into(),
    };
    let mut h = harness(true);
    let app = h.state_mut();
    let mut passwords = crate::secrets::Passwords::new();
    for (name, protocol, logon) in [
        ("Login", Protocol::Ftp, Logon::Normal),
        ("SSH", Protocol::Sftp, Logon::KeyFile),
        ("Storage", Protocol::S3, Logon::Normal),
        ("Empty", Protocol::Ftp, Logon::Normal),
    ] {
        let site = Site {
            id: name.into(),
            encryption: FtpEncryption::Explicit,
            name: name.into(),
            protocol,
            logon,
            ..Default::default()
        };
        if name != "Empty" {
            passwords.insert(site.id.clone(), format!("sample-{name}").into());
        }
        app.sites.push(site);
    }
    app.paths = Some(paths.clone());
    let key = crate::secrets::Key::derive("test master", None).unwrap();
    app.vault
        .save(Some(&paths), &app.sites, &passwords, Some(key))
        .unwrap();
    app.vault = Vault::new(config::load_sites(&paths).unwrap().security, None);
    let file = temp.path().join("sites.toml");
    let before = fs::read(&file).unwrap();
    app.open_site_manager(None);
    h.run_steps(6);
    assert!(h.state().vault.locked());
    h.get_by_label("Copy password").click();
    h.run_steps(4);
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert!(h.state().vault.locked());
    h.get_by_label("Show password").click();
    h.run_steps(4);
    h.event(egui::Event::Text("test master".into()));
    h.run_steps(2);
    h.get_by_label("Unlock").click();
    h.run_steps(3);
    wait(&mut h, "unlock to reveal", |app| app.master.is_none());
    h.run_steps(4);
    h.get_by_label("Hide password").click();
    h.run_steps(3);
    for (name, label) in [
        ("Login", "password"),
        ("SSH", "passphrase"),
        ("Storage", "secret key"),
    ] {
        h.get_by_label(&format!("{name}\nno host")).click();
        h.run_steps(4);
        h.get_by_label(&format!("Copy {label}")).click();
        let mut copied = false;
        for _ in 0..4 {
            h.step();
            copied |= h.output().platform_output.commands.iter().any(|c|
                matches!(c, egui::OutputCommand::CopyText(text) if text == &format!("sample-{name}")));
        }
        assert!(copied, "copy failed for {name}");
        h.get_by_label(&format!("Show {label}")).click();
        h.run_steps(3);
        assert!(h.query_by_label(&format!("Hide {label}")).is_some());
        assert!(
            h.query_all_by_role(egui::accesskit::Role::TextInput)
                .any(|node| node.accesskit_node().value() == Some(format!("sample-{name}")))
        );
    }
    h.get_by_label("Empty\nno host").click();
    h.run_steps(4);
    let check_disabled = |h: &Harness<'_, App>| {
        for label in ["Show password", "Copy password"] {
            assert!(h.get_by_label(label).accesskit_node().is_disabled());
        }
    };
    check_disabled(&h);
    h.get_by_label("Login\nno host").click();
    h.run_steps(4);
    h.get_by_label("Show password").click();
    h.run_steps(4);
    h.get_by_label("Close").click();
    h.run_steps(3);
    h.state_mut().open_site_manager(None);
    h.run_steps(4);
    assert!(h.query_by_label("Show password").is_some());
    assert!(fs::read(&file).unwrap() == before);
    h.get_by_label("Clear saved password").click();
    h.run_steps(4);
    check_disabled(&h);
}
