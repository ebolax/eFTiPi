# Changelog

## 1.0.1

### Drag and drop

- Drag files and folders onto a folder in the same pane to move them, or
  onto a folder in the other pane to copy them. Drop on `..` to target the
  parent folder. The row disappears at the root of each pane.
- A blue outline shows the destination. Drop on a column header, empty
  space or the edge of the other list to copy into its current folder,
  even when every visible row is a folder.
- Use the mouse wheel while dragging, or hold the pointer at the top or
  bottom edge of a list to scroll slowly.
- Resolve name conflicts before moving items. Overwrite matching files,
  keep both items with a numbered name, or skip an item. Overwriting a
  folder merges its contents and keeps files found only in the destination.
  You can apply a choice to the remaining file or folder conflicts in the
  same move.
- Drag files and folders from Finder onto a remote folder or `..` to
  upload directly there. The blue outline shows the destination, and
  holding the pointer near the top or bottom scrolls the list.

### Find files

- Find files opens at a more compact height and stays the same size as
  results arrive. Columns scale with the window and remember your adjustments.
  Double-click a divider to restore the default proportions.
- Right-click a result to show it in its folder, copy the full path or
  transfer selected items to the opposite pane. Press `Esc` to dismiss an
  open menu or close the search window.
- Delete local or remote files and folders from the results using the
  **Delete** button or the context menu. Review the paths before confirming.
  Deleting a folder also removes items that did not match the search.

### File lists and keyboard shortcuts

- Press `Option+Tab` to switch between the local and remote lists while
  connected. Each pane keeps its selection.
- Select nonadjacent items in either pane. Move the blue focus outline
  with `Cmd+↑` or `Cmd+↓`, release `Cmd`, then press `Space` to toggle
  the focused item. Press `Esc` in a file list to clear both panes’
  selections in the active tab.
- Fixed `Shift+↑` and `Shift+↓` so the selection grows and shrinks from
  a fixed starting row. `Cmd+Shift+↑` and `Cmd+Shift+↓` now do nothing.
- Open the context menu with `Shift+F10` or `Ctrl+Return`. The first enabled
  command receives focus. Use `↑` and `↓` to navigate, `Return` to
  choose a command and `Esc` to close the menu.
- Right-click empty space below the rows to open the current folder’s
  menu without changing the selection.

## 1.0.0

eFTiPi 1.0.0 is the first stable release of eFTiPi, a file transfer client
for Apple Silicon Macs running macOS 11 or later. Browse local and remote
folders side by side, move files between them and edit files on a server
with your preferred Mac app.

### Connections and saved sites

- Connect over SFTP, FTP, FTPS or WebDAV, or work with Amazon S3 and
  compatible object stores. Keep multiple connections open in tabs.
- Save connections in Site Manager or import them from FileZilla and
  OpenSSH. Move sites and saved credentials between Macs with a
  password-protected `.eftipi` file.
- Set an optional master password to protect saved credentials. Reveal or
  copy individual passwords, SSH key passphrases and S3 secret keys in
  Site Manager.

### Files and transfers

- Drag files and folders between panes. Search by name, compare directories,
  browse matching folders together and bookmark frequently used locations.
- Track transfers across tabs in one queue. Run up to ten transfers in
  parallel, set separate upload and download speed limits and retry failed
  transfers.
- When a destination file exists, choose whether to overwrite, resume,
  rename or skip it. Apply a decision to the rest of a copy operation or
  set a default based on file size or modification time.

### Remote editing and the Mac interface

- Open remote files in TextEdit or another app of your choice. Review
  changes before uploading. When reopening a file, keep the local copy or
  download the latest version from the server.
- Use the macOS menu bar and keyboard shortcuts. Choose a light, dark or
  system theme and adjust font size, row height, pane widths and columns.
