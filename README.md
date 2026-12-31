# eFTiPi

<img src="assets/icon/eftipi.png" width="128" alt="eFTiPi app icon">

eFTiPi is a file transfer client for Apple Silicon Macs running macOS 11 or
later. Browse local and remote folders side by side, drag files between them
and track transfers across multiple server tabs.

[Connect](#connect-to-a-server) · [Site Manager](#site-manager) ·
[Files and transfers](#work-with-files) · [Layout](#adjust-the-layout) ·
[Passwords](#saved-sites-and-passwords) · [Keyboard shortcuts](#keyboard-shortcuts)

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

Without a scheme, port 21 selects FTP and port 990 selects implicit FTPS.
Other ports and a blank port default to SFTP. With `ftp://`, a server that
declines TLS can receive your credentials and files unencrypted. Use
`ftpes://` to require the TLS upgrade. For S3 and compatible object stores,
configure the endpoint and credentials in Site Manager.

### Tabs

Click **+** or press `Cmd+T` to open another connection. Switching tabs leaves
transfers running in the background. Click a tab’s **×** or middle-click it
to close that connection. Closing a background tab leaves the current tab
selected. Closing the last tab leaves an empty **New tab**.

## Site Manager

Open **File → Site Manager…** or click **Site Manager** on the toolbar.
To connect directly to a saved site, click the arrow beside **Site Manager**
on the toolbar and choose the site.

Use **File → Import sites** to import FileZilla sites or OpenSSH entries
from `~/.ssh/config`.

- **New site** adds a draft at the top of the list. Edit any field to save
  it. You can fill in the host later, before connecting. Closing the window
  discards untouched drafts.
- The selected row is highlighted. Each site shows its name in bold and
  its host in smaller type. Double-click a site to connect, or right-click
  it and choose **Connect** or **Delete**.
- Use the copy button to duplicate the selected site. Deleting a site
  requires confirmation and also removes its saved password.
- Drag the divider to resize the list or a corner to resize the window.
  Both sizes persist across launches. The list remembers where you scrolled
  until you quit eFTiPi. It starts at the top on the next launch.

### Saving changes

Text fields save when you leave the field. Other controls, duplicates and
confirmed deletions save immediately. Switching sites, connecting, closing
Site Manager with **Close**, **×** or `Esc`, and quitting the app also save
pending edits.

Look for **Unsaved changes** or **Saved** at the bottom of the window.
If saving fails or you cancel the master password prompt, the window stays
open with your edits. Hover over **Save failed** for details and click
**Retry** to try again.

## Work with files

The left pane shows local files and the right pane shows the server.
Double-click a folder to open it. Changing folders scrolls to the top.
Refreshing the same folder keeps your scroll position. Click a column
heading to sort, then click it again to reverse the order.

- Drag files or folders between panes to upload or download them.
  Double-click a file to transfer it to the other pane’s current folder.
- Use **View → Find files…** to search from the active pane. Enter part of a
  name or a pattern such as `*.log`. Double-click a result to reveal it in
  its folder.
- **View → Directory comparison** highlights differences between the panes.
  **View → Synchronized browsing** links folder navigation on both sides.
- Edit a remote file locally and review the prompt to upload your changes.
- The bottom panel lists queued, failed and successful transfers. Use
  **Parallel** to change how many files transfer at once. Retry failed
  transfers from **Transfer** and [set speed limits](#transfer-speed-limits)
  in **Settings**.

Enable **View → Message log** to follow remote folder deletions.
Each folder appears in green as **Deleted** with its path after the server
confirms removal. Successful file deletions are silent. Failed file and
folder operations appear in red with the path and error. WebDAV reports
a collection as one item.

### Transfer speed limits

Open **eFTiPi → Settings…** (`Cmd+,`). Under **Speed limits**, set
**Downloads** and **Uploads** separately. Click a number, type a
value in KiB/s and press `Return`, or drag the number left or right. Hold
`Shift` while dragging for finer control.

Each direction accepts 0 to 1,000,000 KiB/s. Set either value to **0** to
remove that limit. Both are unlimited by default. Changes apply immediately
and are saved for the next launch.

All tabs share each limit. For example, set **Downloads** to `2048` and
**Uploads** to `0` to limit all downloads combined to 2 MiB/s while leaving
uploads unrestricted.

### When a file already exists

Choose the default under **Transfer → If the target file exists**. Only this
menu changes the default. The source is the file you are copying and the
target is the existing file at the destination.

| Action | Result |
| --- | --- |
| Ask | Show the source and target paths, sizes and dates before you decide. |
| Overwrite | Replace the target from the beginning. |
| Overwrite if source newer | Replace the target only if the source has a later modification time. |
| Overwrite if different size | Replace the target when the byte counts differ, even if the target is newer. |
| Overwrite if different size or source newer | Replace the target if either condition is true. |
| Resume | Continue from the target’s current size if it is smaller. Skip an equal-sized target. Overwrite a larger target from the beginning. |
| Rename | Keep the original and save the incoming copy under the first available numbered name, such as `report 1.txt`, then `report 2.txt`. |
| Skip | Leave the target untouched and move on. |

Use **Resume** only for a partial copy of the same file. It checks the byte
count without comparing file contents.

With **Ask**, use the checkbox below the actions to apply your answer to
the remaining conflicts in this copy operation, including subfolders. The
checkbox remembers its last state across all tabs until you quit. Each new
copy operation asks again. Uncheck the box to keep it off for later prompts.
It starts unchecked after a restart. **Cancel transfer** or `Esc` cancels only
the displayed file.

## Adjust the layout

Choose **eFTiPi → Settings…** in the macOS menu bar or press `Cmd+,` to
change the theme. Choose **Follow the system**, **Dark** or **Light**.
Changes take effect immediately and persist across launches.

Choose **Font size** to change text across all panels. The choices are 12,
12.5, 13, **13.5** (default), 14, 14.5 and 15 pt. Message log timestamps and
file permissions remain 1 pt smaller than the main text.

Choose **File list row height** to adjust both panes independently of font size.
The choices are 17.5, 19.5, **21.5** (default), 23.5, 25.5 and 27.5 pt.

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

## Saved sites and passwords

eFTiPi stores connection settings and encrypted passwords, SSH key
passphrases and S3 secret keys together in `sites.toml`. Site names, hosts
and usernames remain readable. Use Site Manager to change connection
details. Editing the file by hand can make saved passwords unreadable.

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

eFTiPi does not store your master password. It no longer uses macOS
Keychain. Earlier Keychain entries remain untouched. Re-enter those
passwords in Site Manager.

Settings and data are in `~/Library/Application Support/org.ebolax.eftipi/`.
The folder also contains `ui.ron` for layout preferences, `bookmarks.toml`,
`queue.toml`, `trusted_certificates`, `known_hosts` and `logs/`. eFTiPi does
not automatically migrate RustZilla profiles.

## Keyboard shortcuts

### Window and tabs

Close Site Manager or dismiss any blocking dialog before using tab shortcuts.

| Shortcut | Action |
| --- | --- |
| `Cmd+,` | Open Settings from the macOS app menu. |
| `Cmd+T` | Open a new tab. |
| `Cmd+W` | Close the active tab. When Settings is open, close Settings instead. |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Switch to the next / previous tab, wrapping at either end. |
| `Cmd++` or `Cmd+=` / `Cmd+-` | Zoom the whole interface in / out. |
| `Cmd+0` | Reset interface zoom. This keeps the font size you chose in Settings. |
| `Cmd+H` / `Cmd+Option+H` | Hide eFTiPi / hide other apps. |
| `Cmd+Q` | Quit eFTiPi, saving pending site changes. |

### File lists

Click the local or remote list first. While typing in a field, text editing
takes precedence over file-list shortcuts.

| Shortcut | Action |
| --- | --- |
| `Cmd+R` or `F5` | Refresh both panes. Each pane’s refresh button refreshes only that side. |
| `Cmd+F` | Open Find files for the active pane. |
| `↑` / `↓` | Move one item up / down. |
| `Page Up` / `Page Down` | Move up / down by 15 entries. |
| `Home` / `End` | Jump to the first / last item. |
| `Shift` + a movement key | Select a range. Add `Cmd` to keep the previous selection too. |
| Type the start of a name | Select the first visible match, ignoring case. Pause for a second to start a new prefix. |
| `Cmd+A` | Select all visible entries, respecting the filter. |
| `Cmd+click` | Toggle one item. Also works in search results. |
| `Shift+click` / `Cmd+Shift+click` | Select a range / add a range to the selection. |
| `Return` | Open one selected folder, transfer one file, or transfer all selected items. |
| `Backspace` (Mac `⌫`) | Go to the parent folder. |
| `F2` | Rename one selected item. |
| Forward Delete (`⌦` or `Fn+⌫`) | Ask to delete the selection. Confirming also deletes folder contents. |

### Fields and dialogs

| Shortcut | Action |
| --- | --- |
| `Return` in Quickconnect | Connect using the current fields. |
| `Return` in a path field | Open the entered path. |
| `Return` in the search pattern | Start the search. |
| `Return` in a login or master password prompt | Submit the entered details. |
| `Return` in a create-folder, rename, permissions or bookmark dialog | Apply the action when the input is valid. |
| `Return` in a deletion confirmation | Confirm deletion of the selected files and folders. |
| `Return` in the remote edit prompt | Upload the changed file. |
| `Return` in a message dialog | Acknowledge the message. |
| `Esc` in Settings | Close Settings. |
| `Esc` in Site Manager | Dismiss an open menu or deletion prompt first. Otherwise save pending edits and close. |
| `Esc` in a file conflict | Cancel the displayed transfer, even if the checkbox is selected. |
| `Esc` in a confirmation or password prompt | Dismiss the prompt without confirming it. |

### Text editing

| Shortcut | Action |
| --- | --- |
| `Tab` / `Shift+Tab` | Move focus forward / back between controls. |
| `Cmd+A` | Select all text in the field. |
| `Cmd+C` / `Cmd+X` / `Cmd+V` | Copy / cut / paste. Password fields block copying the secret. |
| `Cmd+Z` / `Cmd+Shift+Z` or `Cmd+Y` | Undo / redo in fields with edit history. |
| `←` / `→` or `Ctrl+B` / `Ctrl+F` | Move one character left / right. |
| `Ctrl+P` / `Ctrl+N` | Move up / down one line. |
| `Option+←` / `Option+→` or `Ctrl+←` / `Ctrl+→` | Move one word at a time. |
| `Cmd+←` / `Cmd+→` or `Ctrl+A` / `Ctrl+E` | Move to the start / end of the line. |
| `Cmd+↑` / `Cmd+↓` | Move to the beginning / end of the text. |
| `Shift` + an arrow shortcut | Extend the text selection. |
| `Ctrl+H` / `Ctrl+W` | Delete the previous character / previous word. |
| `Option+⌫` / `Option+⌦` or `Ctrl+⌫` / `Ctrl+⌦` | Delete the previous / next word. |
| `Cmd+⌫` / `Cmd+⌦` or `Ctrl+U` / `Ctrl+K` | Delete to the start / end of the paragraph. |

## Credits and license

eFTiPi is an independent fork of [RustZilla](https://github.com/ortic/RustZilla)
by Remo Laubacher. It started from [RustZilla 0.2.1, commit 7ba8272](https://github.com/ortic/RustZilla/tree/7ba827225bc034b5919f34f43aafb0de811a97d0).
The original desktop interface, transfer engine, protocol implementations,
artwork and tests come from that project.

The original RustZilla code is copyright © 2026 Remo Laubacher.
Changes are copyright © 2026 eFTiPi contributors.

eFTiPi is distributed under the [MIT License](LICENSE). See [NOTICE](NOTICE)
for attribution and a summary of modifications.
