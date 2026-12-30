//! Optional OpenSSH test. Set EFTIPI_TEST_SFTP to host:port:user:password
//! for a test account with a writable `upload` directory in its home folder.

mod common;

use std::fs;

use eftipi_remote::{Auth, SshParams};

fn params(dir: &std::path::Path) -> Option<SshParams> {
    let setting = std::env::var("EFTIPI_TEST_SFTP").ok()?;
    let parts: Vec<&str> = setting.splitn(4, ':').collect();
    let [host, port, user, password] = parts[..] else {
        panic!("EFTIPI_TEST_SFTP must have the form host:port:user:password");
    };
    Some(SshParams {
        host: host.into(),
        port: port.parse().expect("a port"),
        username: user.into(),
        auth: Auth::Password(password.into()),
        pin: None,
        known_hosts: dir.join("known_hosts"),
        on_touch: None,
        on_prompt: None,
        jump: None,
    })
}

#[test]
fn openssh_round_trip() {
    let dir = std::env::temp_dir().join(format!("eftipi-it-{}", std::process::id()));
    let Some(params) = params(&dir) else {
        eprintln!("EFTIPI_TEST_SFTP isn't set: skipped");
        return;
    };
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    common::round_trip(eftipi_remote::Params::Sftp(params), &dir, common::ALL);
    let _ = fs::remove_dir_all(&dir);
}
