# eFTiPi

eFTiPi is a file transfer client for Macs with Apple Silicon. Browse
local and remote folders side by side, drag files between them and track
transfers across multiple server tabs.

## Run from source

The only supported target is `aarch64-apple-darwin` on macOS 11 or later.
Use stable Rust 1.101.0 or later with Cargo. To update an existing rustup
installation, run `rustup update stable`. From the repository root, run

```sh
cargo run --locked -p eftipi-app --bin eftipi
```

For an optimized build, run `cargo build --locked --release -p eftipi-app`.
The executable is `target/aarch64-apple-darwin/release/eftipi`.

To build a local app bundle, DMG and ZIP for the current version, run

```sh
./scripts/release.sh --dry-run "$(./scripts/set-version.sh)"
```

The packages are saved in `artifacts/` and signed locally without notarization.

## Connect to a server

Enter a server address in Quickconnect, supply the login details and connect.
Use an explicit scheme when your server listens on a custom port.

| Server address | Connection |
| --- | --- |
| `ftpes://files.example.com` | FTP with a required TLS upgrade on port 21 |
| `ftps://files.example.com` | FTP with TLS from the start on port 990 |
| `ftp://files.example.com` | FTP on port 21, with a TLS upgrade if available |
| `sftp://files.example.com` | SFTP over SSH on port 22 |
| `https://files.example.com` | WebDAV over HTTPS |

A hostname alone defaults to SFTP. With `ftp://`, eFTiPi can send credentials
and files unencrypted if the server declines TLS. Use `ftpes://` when the
server requires explicit FTPS. For S3 and compatible object stores, open
Site Manager to configure an endpoint and credentials.

## Work with files

- Queue folders, set speed limits, retry failed transfers and resume where supported.
- Choose how to handle existing files, compare folders and search remote directories.
- Edit a remote file locally and review the prompt to upload your changes.
- Import sites from FileZilla or OpenSSH. Use passwords, SSH keys, an SSH agent
  or supported FIDO security keys.

Saved passwords and key passphrases use macOS Keychain.
Open **Help → About eFTiPi** to locate site settings, trusted certificates,
known hosts and logs. eFTiPi keeps its own settings and keychain entries.
It does not automatically migrate RustZilla profiles.

## Development

The Rust workspace contains [eftipi-app](crates/eftipi-app), the eframe/egui
desktop application, and [eftipi-remote](crates/eftipi-remote), the protocol
implementations and integration tests.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --no-fail-fast
```

The test suite runs local protocol servers and headless UI scenarios.
The optional OpenSSH test only connects when `EFTIPI_TEST_SFTP` is set to
`host:port:user:password`. Use a dedicated test account with a writable
`upload` directory in its home folder.

## Credits and license

eFTiPi is an independent fork of [RustZilla](https://github.com/ortic/RustZilla)
by Remo Laubacher. It started from [RustZilla 0.2.1, commit 7ba8272](https://github.com/ortic/RustZilla/tree/7ba827225bc034b5919f34f43aafb0de811a97d0).
The original desktop interface, transfer engine, protocol implementations,
artwork and tests come from that project.

The original RustZilla code is copyright © 2026 Remo Laubacher.
Changes are copyright © 2026 eFTiPi contributors.

eFTiPi is distributed under the [MIT License](LICENSE). See [NOTICE](NOTICE)
for attribution and a summary of modifications.
