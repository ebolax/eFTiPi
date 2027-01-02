# eFTiPi

<img src="assets/icon/eftipi.png" width="128" alt="eFTiPi app icon">

eFTiPi is a file transfer client for Apple Silicon Macs running macOS 11 or
later. Browse local and remote folders side by side, drag files between them
and track transfers across multiple server tabs. Connect over SFTP, FTP,
FTPS or WebDAV, or work with Amazon S3 and compatible storage.

<a href="https://buymeacoffee.com/ebolax" target="_blank">
  <img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" height="45">
</a>

[Connect](#connect-to-a-server) · [Site Manager](#site-manager) ·
[Files and transfers](#work-with-files) ·
[Keyboard selection](#select-files-with-the-keyboard) ·
[Find files](#find-files) · [Drag and drop](#drag-and-drop) ·
[Move conflicts](#move-conflicts) · [Remote editing](#edit-remote-files) ·
[Layout](#adjust-the-layout) ·
[Passwords](#saved-sites-and-passwords) · [Keyboard shortcuts](#keyboard-shortcuts) ·
[Release notes](CHANGELOG.md)

With eFTiPi active, look in the macOS menu bar for **File**, **Transfer**,
**Bookmarks** and **View**. The window starts with the toolbar and Quickconnect.
Press `Cmd+,` to open **Settings…**.

[![eFTiPi](screenshot1.png)](screenshot1.png)

## Installation

This guide covers the current source tree. Some features may be unavailable
in the latest release. See the [release notes](CHANGELOG.md) for details.

### Install with Homebrew

Install the [eFTiPi cask](https://github.com/ebolax/homebrew-tap/blob/main/Casks/eftipi.rb) with [Homebrew](https://brew.sh/).

```sh
brew install --cask ebolax/tap/eftipi
```

The fully qualified name [grants trust to this cask](https://docs.brew.sh/Tap-Trust). You can install it without granting trust to the entire tap.

| Task | Command |
| --- | --- |
| Upgrade | `brew upgrade --cask ebolax/tap/eftipi` |
| Uninstall | `brew uninstall --cask ebolax/tap/eftipi` |

### Install from a DMG or ZIP

Download the Apple Silicon DMG or ZIP from [GitHub Releases](https://github.com/ebolax/eFTiPi/releases/latest).

- **DMG** — Open the disk image and drag **eFTiPi** onto the **Applications** shortcut.
- **ZIP** — Extract the archive and move `eFTiPi.app` to **Applications**.

## First launch and Gatekeeper

The [packaging script](scripts/release.sh) signs `eFTiPi.app` with an ad hoc signature and skips Apple notarization. Gatekeeper may block a downloaded copy on first launch.

1. Open **eFTiPi** from **Applications** in Finder. If it opens, you’re done.
2. If macOS cannot verify the developer or check the app for malicious software, dismiss the alert. Continue only if you trust the source and are confident the app is intact.
3. Open **System Settings → Privacy & Security**. Under **Security**, find the notice for eFTiPi and click **Open Anyway**.
4. Authenticate if prompted and confirm **Open**.

**If macOS says the app is damaged or will harm your Mac, stop.** Do not override that warning. See Apple’s [Safely open apps on your Mac](https://support.apple.com/en-us/102445) for guidance.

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

### Move sites between Macs

Choose **File → Export sites…**, save the `.eftipi` file and create an export
password. The file encrypts all saved sites and their saved credentials.
Keep the password separately. You will need it to open the file, even if
you use a master password.

On the other Mac, choose **File → Import sites → Import from eFTiPi file…**
and enter the export password. eFTiPi adds new sites in order and keeps
existing sites and their passwords unchanged. It recognizes a site by its
saved ID, so separate profiles for the same server can coexist. Imported
passwords use the destination Mac’s eFTiPi protection settings.

Key files and AWS profiles stay on the original Mac. Check their paths and
any local folders after importing.

### Manage saved sites

- **New site** adds a draft at the top of the list. Edit any field to save
  it. You can fill in the host later, before connecting. Closing the window
  discards untouched drafts.
- The selected row is highlighted. Each site shows its name in bold and
  its host in smaller type. Double-click a site to connect, or right-click
  it and choose **Connect** or **Delete**.
- Use the copy button beside **New site** to duplicate the selected site.
  The copy button beside a password copies only that credential. Deleting
  a site requires confirmation and removes its saved password.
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

While connected, press `Option+Tab` to switch between the lists. Each
pane keeps its selection and the arrow keys act on the focused list.
Double-click a file to copy it into the other pane’s current folder.

- **View → Directory comparison** highlights differences between the panes.
  **View → Synchronized browsing** links folder navigation on both sides.
- Choose **Bookmarks → Add bookmark…** to save the current folders. For a
  saved connection, you can limit the bookmark to that site. Choose its
  name from **Bookmarks** to return to those folders.

Long file names, transfer paths and log messages may appear shortened in
the middle. The full file names and paths stay unchanged.

Enable **View → Message log** to follow remote folder deletions.
Each folder appears in green as **Deleted** with its path after the server
confirms removal. Successful file deletions are silent. Failed file and
folder operations appear in red with the path and error. WebDAV reports
a collection as one item.

### Select files with the keyboard

In either file list, use `↑` or `↓` to select a starting row. You can
also click a file or folder. While connected, press `Option+Tab` to switch
panes. Each pane remembers its own selection.

A **thin blue outline** marks the focused row in the active list. A **blue
background** marks each selected item. You can move the outline to inspect
another row while keeping the same files selected.

#### Select separate items

Suppose a folder contains five files and you want the first, third and
fifth. Hold `Cmd` only while moving with the arrows.
**Release `Cmd` before pressing `Space`.**

| What you do | Focused file | Selected files |
| --- | --- | --- |
| Press `Home` to select file 1 | 1 | 1 |
| Hold `Cmd` and press `↓` twice | 3 | 1 |
| Release `Cmd` and press `Space` | 3 | 1, 3 |
| Hold `Cmd` and press `↓` twice | 5 | 1, 3 |
| Release `Cmd` and press `Space` | 5 | 1, 3, 5 |

To remove file 3 from this selection, hold `Cmd` and press `↑` twice.
Release `Cmd` and press `Space`. Files 1 and 5 stay selected, and the
outline stays on file 3. Pressing `Return` now transfers **only files 1
and 5** to the folder open in the opposite pane. With a single folder
selected, `Return` opens it.

#### Select a continuous range

Use `↑` or `↓` alone to select one row and start a new range. Hold
`Shift` and press `↓` or `↑` repeatedly. The starting row stays fixed.
For example, start on file 3 and press `Shift+↓` twice to select files
3 through 5. Press `Shift+↑` once to shrink the selection to files 3 and 4.
Keep going past file 3 to extend the range in the other direction.

`Cmd+Shift+↑` and `Cmd+Shift+↓` have no effect. To keep a range and add
another file, move to it with `Cmd+↑` or `Cmd+↓`, release `Cmd` and press
`Space`. With a mouse, `Cmd+click` toggles an item and `Cmd+Shift+click`
adds a range.

#### Clear the selection

Press `Esc` in a file list to clear **both panes in the active tab**.
The outline stays in place, so you can press `Space` to select that row
again. An open menu or dialog handles `Esc` first. While editing a text
field, use the [text editing shortcuts](#text-editing).

### Find files

Choose **View → Find files…** or press `Cmd+F` to search from the active
pane. Choose **This computer** or **The server**. The **In** field sets
the starting folder. In **Name**, enter part of a name or a pattern such
as `*.log`. Press `Return` in the name field or click **Search**. Switching
sides stops the current search and clears its results but keeps the name
pattern.

The results scroll within the window. Drag a column divider to resize
the columns. Find files remembers the proportions as you resize the window.
Double-click a divider to restore the defaults.

- Double-click a result or choose **Show in the list** to select it in its
  folder. Use **Directory** to distinguish items with the same name.
- Use `Cmd+click` to select several results. Right-click a selected row to
  keep the group, or right-click a different row to act on that item alone.
  **Copy full path** copies one path per line.
- **Download here** copies server results to the open local folder.
  **Upload here** copies local results to the open server folder.
- To delete items permanently, choose **Delete** beside the transfer button
  or in the context menu. Check the paths before confirming.
  **Deleting a folder removes everything inside it**, including items that
  did not match the search. If you select a folder and its contents, the
  confirmation lists the folder once. Successfully deleted items disappear
  from the results.
- Press `Esc` to dismiss the context menu or cancel a deletion prompt.
  With neither open, `Esc` closes Find files and stops any running search.

### Context menus

Right-click a file or folder for actions on that item. To act on several
items, right-click any item in the selection. Right-click empty space
below the rows or the `..` row to open the **current folder’s** menu.
You can choose **Create directory** or **Refresh** without losing your
selection.

To use the keyboard, press `Shift+F10` or `Ctrl+Return` in the active list.
The menu opens for the selection, or for the current folder if no item
is selected. Focus starts on the first enabled command. Use `↑` and `↓`
to cycle through enabled commands, `Return` to choose one or `Esc` to
return to the list.

### Drag and drop

Select one or more files or folders and drag any selected item. Check the
blue outline before releasing the mouse. A single outlined row targets
that folder. An outline around the whole list targets its current folder.

| Drop target | Result |
| --- | --- |
| Folder in the same pane | Move the selection into that folder. |
| Folder in the other pane | Copy the selection into that folder. |
| `..` in the same pane | Move the selection up one level. |
| `..` in the other pane | Copy the selection into that pane’s parent folder. |
| Column header, empty space or edge of the other list | Copy the selection into that pane’s current folder. |

You can also drag files and folders from Finder onto the remote list.
Drop on a folder to upload into it, or on `..` to upload one level
above the open remote folder. Dropping elsewhere in the window uploads to
the open remote folder. Originals stay on your Mac.

Both panes stay in their current folders. The `..` row is hidden at the
root. If every row is a folder, aim for the left or right edge of the
other list until the entire list is outlined.

While dragging, use the mouse wheel to scroll the list under the pointer.
Hold the pointer at the top or bottom edge to scroll slowly. Move away
from the edge to stop automatic scrolling.

Copies use your [file conflict settings](#when-a-file-already-exists).
Moves have [separate conflict choices](#move-conflicts).

On S3, you can move objects and folders within a bucket. Moving a folder
involves copying objects and removing the originals. An interruption can
leave copies in both locations. Buckets cannot be moved.

### Move conflicts

When you move items within one pane, eFTiPi asks before overwriting an
existing item, regardless of the default for uploads and downloads.

- For files, **Overwrite** replaces the target. You can also use the size
  and date rules in the [copy options](#when-a-file-already-exists).
  If a condition is unmet, the source stays in place.
- For folders, **Overwrite** merges their contents, including subfolders.
  Matching files are replaced. Files found only in the target are kept.
  If a file and a folder share a name inside the merge, both stay in place
  and the message log shows which item was skipped.
- **Rename** moves the incoming item under a numbered name. **Skip** leaves
  both items untouched. These are the available choices when a file and a
  folder share a name.

Click **OK** to confirm. Use the checkbox to repeat your decision for
remaining file conflicts or remaining folder conflicts in this move.
For example, skipping all matching files still lets you decide what to do
with a matching folder. Each new move asks again.

**Cancel move** or `Esc` stops the current item and the rest of the move.
Items already moved stay at their destinations. **Resume** is available
only for uploads and downloads.

### Edit remote files

Right-click a file in the remote pane and choose **View/Edit**. eFTiPi
downloads a temporary copy and opens it in TextEdit. To use another app,
go to **eFTiPi → Settings… → Remote file editor** and click **Choose…**.
Your choice applies to all remote file types across tabs and restarts.
**Reset** restores TextEdit. Local files keep their macOS app associations.

When you save the temporary copy, eFTiPi asks whether to replace the file
on the server. **Upload** sends the changes and keeps watching for saves.
**Not now** skips this upload and keeps watching. **Upload and stop editing**
sends the changes and ends monitoring.

**If someone else may have changed the file**, check the server version
before uploading. eFTiPi does not automatically detect changes on the
server. Choose **View/Edit** again in the same tab.

| Choice | What happens |
| --- | --- |
| Reopen local file | Opens your existing temporary copy. This is the default. |
| Discard local copy and download again | Opens a fresh copy from the server and watches that copy for saves. |
| Cancel or `Esc` | Leaves the current copy and editor untouched. |

After a successful download, close the old editor window without saving
and continue in the new one. If the download fails or you save the local
copy during the download, eFTiPi keeps the local copy.

To finish without another upload, choose **File → Stop editing** and select
the file. Save any changes you want to keep elsewhere first. eFTiPi removes
the temporary copy when you stop editing.

### Manage transfers

The bottom panel shows transfers from all server tabs. Use **Parallel** to
transfer between 1 and 10 files at a time. Set separate [speed limits](#transfer-speed-limits)
for downloads and uploads in Settings.

| Tab | What it shows |
| --- | --- |
| **Queued files** | Files waiting to start, transferring or awaiting a decision. |
| **Failed transfers** | Transfers that failed or were cancelled. |
| **Successful transfers** | Completed files and files skipped by your conflict rules. |

Right-click anywhere on a row, including file names, error messages and
empty cells. Choose **Cancel** to stop a pending or active transfer,
**Retry** to queue a failed or cancelled transfer again, or **Remove** to
take an inactive entry off the list. Removing an entry leaves files on disk
and on the server untouched.

Use **Transfer → Cancel all transfers** to stop all pending and active transfers.
**Transfer → Retry failed transfers** retries all failed and cancelled transfers. **Transfer → Clear finished transfers** clears completed,
skipped, failed and cancelled entries across all tabs.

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

For uploads and downloads, choose the default under **Transfer → If the
target file exists**. Only this menu changes the default. The source is
the file you are copying and the target is the existing file at the
destination.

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

If you choose **Skip**, an overwrite condition is unmet or **Resume** finds
an equal-sized file, the target stays unchanged. In **Successful transfers**,
the **Status** column shows **Skipped** and the reason.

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

**Font size** and **Row height** apply to the message log, both file lists
and the transfer queue. You can adjust them independently.

| Setting | Default | Available sizes (pt) |
| --- | --- | --- |
| Font size | 13.5 pt | 12, 12.5, 13, 13.5, 14, 14.5, 15 |
| Row height | 21.5 pt | 17.5, 19.5, 21.5, 23.5, 25.5, 27.5 |

Timestamps and file permissions use the same font size as the other text.
Long log messages can wrap onto additional lines.

The local and remote panes start at equal widths. Drag the center divider to
set a split that eFTiPi keeps as the window resizes. Double-click the center
divider or choose **View → Equalize pane widths** to restore a 50/50 split.

Columns scale with their pane. Drag a column divider to change the proportions.
eFTiPi remembers them separately for each side. Double-click any column
divider to restore that pane’s default proportions. If the columns reach
their minimum widths, scroll horizontally to see the rest.

Drag the bottom edge of the message log or the top edge of the transfer
queue to resize them. eFTiPi remembers both heights between launches.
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
- When a master password is enabled, connecting, saving site changes,
  importing or exporting sites, and viewing or copying a saved credential
  can prompt you to unlock. All tabs share access until you quit. Sites set
  to **Ask for password** still prompt for their own passwords.
- Use **Change master password…** to replace the passphrase. Turning off
  protection re-encrypts the saved passwords with the built-in key.
- In **Site Manager**, click the eye to show or hide a saved password, SSH
  passphrase or S3 secret key. Use the copy button beside it to copy the
  value without revealing it. If the vault is locked, enter your master
  password first. Once unlocked, both buttons are disabled for empty entries.
  Switching sites, closing Site Manager or leaving the app hides the value.
  Hiding it does not clear the clipboard.
- In **Site Manager**, enter a replacement password or choose **Clear saved
  password**. Leaving the field untouched preserves it.

eFTiPi does not store your master password. It no longer uses macOS
Keychain. Earlier Keychain entries remain untouched. Re-enter those
passwords in Site Manager.

Settings and data are in `~/Library/Application Support/org.ebolax.eftipi/`.
Keep backups of this folder private. eFTiPi does not automatically import
RustZilla profiles.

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

Click a file list or press `Option+Tab` to focus it. While typing in a field,
text editing takes precedence over file-list shortcuts. See the
[step-by-step selection example](#select-separate-items).

| Shortcut | Action |
| --- | --- |
| `Option+Tab` | Switch focus between the local and remote lists while connected. Each list keeps its selection. |
| `Cmd+R` or `F5` | Refresh both panes. Each pane’s refresh button refreshes only that side. |
| `Cmd+F` | Open Find files for the active pane. |
| `↑` / `↓` | Move one row and select only that item. |
| `Page Up` / `Page Down` | Move up / down by 15 entries. |
| `Home` / `End` | Jump to the first / last item. |
| `Shift` + a movement key | Extend or shrink the selection from its starting row. |
| `Cmd+↑` / `Cmd+↓` | Move the thin blue focus outline without changing the selection. |
| `Space` | Select or deselect the focused item after releasing `Cmd`. |
| `Esc` | Clear the selections in both panes of the active tab. The focused row stays in place. |
| Type the start of a name | Select the first visible match, ignoring case. Pause for a second to start a new prefix. |
| `Cmd+A` | Select all visible entries, respecting the filter. |
| `Cmd+click` | Toggle one item. Also works in search results. |
| `Shift+click` / `Cmd+Shift+click` | Select a range / add a range to the selection. |
| `Shift+F10` / `Ctrl+Return` | Open the context menu for the selection in the active local or remote pane. With no selection, open the current folder’s menu. |
| `↑` / `↓` in the context menu | Move between enabled items. Press `Return` to choose an item or `Esc` to return to the file list. |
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
| `Return` in **File already being edited** | Confirm the selected option. |
| `Return` in **File changed** | Upload the changed file. |
| `Esc` in **File changed** | Skip this upload and keep watching for saves. |
| `Return` in a message dialog | Acknowledge the message. |
| `Esc` in Find files | Dismiss an open menu or deletion prompt first. Otherwise stop searching and close the window. |
| `Esc` in Settings | Close Settings. |
| `Esc` in Site Manager | Dismiss an open menu or deletion prompt first. Otherwise save pending edits and close. |
| `Esc` in a move conflict | Stop the current item and the rest of this move. |
| `Esc` in an upload or download conflict | Cancel only the displayed transfer, even if the checkbox is selected. |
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
by Remo Laubacher.

The original RustZilla code is copyright © 2026 Remo Laubacher.
Changes are copyright © 2026 eFTiPi contributors.

eFTiPi is distributed under the [MIT License](LICENSE). See [NOTICE](NOTICE)
for attribution and a summary of modifications.
