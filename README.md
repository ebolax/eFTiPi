# eFTiPi

<img src="assets/icon/eftipi.png" width="128" alt="eFTiPi app icon">

eFTiPi is a file transfer client for Macs with Apple Silicon. Browse
local and remote folders side by side, drag files between them and track
transfers across multiple server tabs.

## Run from source

The only supported target is `aarch64-apple-darwin` on macOS 11 or later.
Use stable Rust 1.101.0 or later with Cargo. To update an existing rustup
installation, run `rustup update stable`. From the repository root, run

```sh
cargo app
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
- Set the default for existing files in **Transfer → If the target file exists**.
  With **Ask**, applying an answer to other files affects only the current
  copy operation, including files in subfolders. The checkbox keeps its last
  state across all tabs until you quit. It starts unchecked on the next launch.
  Press Escape to cancel just the transfer shown in the dialog.
  **Overwrite if different size** compares byte counts. **Overwrite if
  different size or source newer** also replaces a same-size target if the
  source is newer. **Rename** keeps both copies by choosing the first free
  numbered name, such as `report 1.txt` or `report 2.txt`.
- Compare folders and search remote directories.
- Edit a remote file locally and review the prompt to upload your changes.
- Import sites from FileZilla or OpenSSH. Use passwords, SSH keys, an SSH agent
  or supported FIDO security keys.

## Adjust the layout

Choose **eFTiPi → Settings…** in the macOS menu bar or press `Cmd+,` to
change the theme. Choose **Follow the system**, **Dark** or **Light**.
Changes take effect immediately and persist across launches.

In the same window, choose **File list row height** to adjust both panes.
The six sizes range from 17.5 pt to 27.5 pt in 2 pt steps. The default is 21.5 pt.

The local and remote panes start at equal widths. Drag the center divider to
set a split that eFTiPi keeps as the window resizes. Double-click the center
divider or choose **View → Equalize pane widths** to restore a 50/50 split.

Columns scale with their pane. Drag a column divider to change the proportions.
eFTiPi remembers them separately for each side. Double-click any column
divider to restore that pane’s default proportions. If the columns reach
their minimum widths, scroll horizontally to see the rest.

Drag the bottom edge of the message log or the top edge of the transfer
queue to resize them. eFTiPi saves both heights separately in `ui.ron`.
Hiding the log keeps its preferred height.

In **Site Manager**, drag the divider to resize the site list or drag a window
corner to resize the whole dialog. eFTiPi remembers both sizes and the main
pane split in `ui.ron` across launches. The site list keeps its scroll position
when you reopen Site Manager and starts at the top after an app restart.

During remote deletion, the message log shows **Deleted** and the path of
each directory the server confirms it removed. Successful file deletions
are silent. Failed file and directory deletions appear in red with the
server error. WebDAV reports a collection as one item.

## Saved sites and passwords

eFTiPi stores site settings in `sites.toml` and layout preferences in `ui.ron`
under `~/Library/Application Support/org.ebolax.eftipi/`. Site passwords, SSH key
passphrases and S3 secret keys are encrypted together in `sites.toml`.
Site names, hosts and usernames remain readable. Edit connection details in
**Site Manager**. Editing authenticated fields directly in the file can
prevent the saved passwords from opening.

Site Manager saves text when the field loses focus. Other controls save
immediately. Switching sites,
connecting, closing the window (including Escape) or quitting saves pending
changes immediately. Duplicating a site or confirming a deletion also saves
immediately. Editing any field is enough to save a new site. A host is only
required to connect. Untouched drafts are discarded on close.
If saving fails or you cancel the unlock prompt, your edits stay in the
window. Choose **Retry** to save them.

**Enable master password** is off by default. The built-in key only obscures
passwords. Anyone with the app and the file can recover them.

- Choose **eFTiPi → Settings… → Security → Enable master password** to use
  a personal passphrase. Keep it safe. Forgotten master passwords cannot be
  recovered.
- The first connection asks for the master password. Saving changes, importing
  sites or changing protection may require unlocking sooner. After a successful
  unlock, all tabs share access until you quit. A site's **Ask for password**
  login still asks for its own password.
- Use **Change master password…** to replace the passphrase. Turning off
  protection re-encrypts the saved passwords with the built-in key.
- In **Site Manager**, enter a replacement password or choose **Clear saved
  password**. Leaving the field untouched preserves it.

The app uses XChaCha20-Poly1305 with a fresh nonce on each write. In master
password mode it derives the key with Argon2id and a random salt. It does
not store the master password. Earlier macOS Keychain entries are neither
read nor deleted. Re-enter those passwords in Site Manager.

The same folder contains `trusted_certificates`, `known_hosts` and `logs/`.
eFTiPi does not automatically migrate RustZilla profiles.

## Keyboard shortcuts

| Action | Shortcut |
| --- | --- |
| Open Settings | `Cmd+,` |
| Refresh both sides | `Cmd+R` or `F5` |
| Find files | `Cmd+F` |
| New tab | `Cmd+T` |
| Close tab | `Cmd+W` |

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
