# Keyboard Shortcuts

DirLite is designed to be keyboard-first. On **macOS**, `Mod` is **`⌘` (Cmd)**; on **Windows / Linux**, `Mod` is **`Ctrl`**.

---

## Global & Connection Tabs

| Shortcut | Action |
|---|---|
| `Mod + K` | Open Command Palette (fuzzy search over actions, connections, recent DNs, saved searches, or type a DN to jump directly) |
| `Mod + N` | New connection |
| `Mod + 1` – `9` | Switch to connection tab 1–9 |
| `Mod + Shift + W` | Close active connection tab |
| `Mod + L` | Toggle Read-Only Lock (unlocking requires confirmation) |

---

## Navigation & Views

| Shortcut | Action |
|---|---|
| `Mod + F` | Focus the DIT tree filter input |
| `Mod + Shift + F` | Open the subtree search drawer |
| `Mod + Shift + S` | Open the searchable schema browser |
| `Mod + Shift + O` | Toggle operational attributes (`+`) in the entry inspector |
| `Mod + Shift + A` | Open the audit log & undo drawer |
| `Mod + Shift + C` | Copy the selected entry's DN |

---

## Editing, CRUD & LDIF

| Shortcut | Action |
|---|---|
| `Mod + E` | Edit the selected entry inline |
| `Mod + S` | Save pending changes *(while in the Entry Editor)* |
| `Mod + Shift + E` | Export the selected entry's subtree as LDIF |
| `Mod + I` | Open LDIF dry-run import dialog |

---

## DIT Tree (when tree pane is focused)

| Key | Action |
|---|---|
| `↑` / `↓` | Move focus up / down one row |
| `→` | Expand node (or move to first child if already expanded) |
| `←` | Collapse node (or move to parent if already collapsed) |
| `Home` / `End` | Jump to first / last visible row |
| `PageUp` / `PageDown` | Scroll by one page |
| `Enter` / `Space` | Select node, trigger **Load more…**, or retry a failed load |
| `F2` | Rename / Move selected entry (`ModifyDN`) |
| `Delete` | Delete selected entry (with subtree count confirmation) |
| `F5` | Refresh children of the focused node |
| `Shift + F10` / `ContextMenu` | Open right-click context menu for the focused node |

---

## Modals, Drawers & Menus

| Key | Action |
|---|---|
| `Escape` | Close the active modal, drawer, menu, or command palette (cancels a running search first; prompts if the Entry Editor has unsaved changes) |
| `↑` / `↓` + `Enter` | Navigate and execute items in the Command Palette or context menu |
| `Enter` | Run query in the Search drawer, or confirm in dialogs |
