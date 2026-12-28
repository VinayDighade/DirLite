<p align="center">
  <img src="app-icon.svg" alt="DirLite icon" width="96" height="96" />
</p>

<h1 align="center">DirLite</h1>

<p align="center">
  A lightweight, cross-platform LDAP &amp; Active Directory desktop browser built with <strong>Rust + Tauri v2 + Svelte 5 + Tailwind CSS v4</strong>.
</p>

<p align="center">
  <img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024_Edition-orange" />
  <img alt="Tauri v2" src="https://img.shields.io/badge/Tauri-v2-24C8DB" />
  <img alt="Svelte 5" src="https://img.shields.io/badge/Svelte-5_Runes-FF3E00" />
  <img alt="Tailwind CSS v4" src="https://img.shields.io/badge/Tailwind_CSS-v4-38BDF8" />
  <img alt="Platforms" src="https://img.shields.io/badge/Platforms-macOS_%7C_Windows_%7C_Linux-lightgrey" />
</p>

DirLite is a fast, zero-clutter replacement for Java/Eclipse-based directory browsers such as Apache Directory Studio. It focuses on one unified 3-pane workspace, keyboard-first navigation, native OS TLS, and safety-by-default write protection.

---

## Performance Targets

| Metric | Target |
|---|---|
| Installer size | `< 15 MB` (`.dmg`, `.msi`, `.exe`, `.deb`, `.rpm`; AppImage is self-contained) |
| Cold startup | `< 300 ms` to first paint |
| Idle memory | `< 50 MB` RAM (Rust backend process) |
| Tree scrolling | `60 fps` with `50,000+` loaded entries (virtualized via `@tanstack/svelte-virtual`) |

---

## Highlights

- **Unified `Connections` Start Screen & Quick Switcher:** Manage saved directories with `ALL` / `LAB` / `PROD` / `LOCAL` environment filtering, last-used timestamps, keyboard navigation (`↑↓` / `↵` / `/`), and instant tab/connection jumping via the Quick Switcher.
- **Progressive-Disclosure Connection Modal:** Configure Active Directory, OpenLDAP, or 389 Directory Server with a Plain / StartTLS / LDAPS selector, collapsible TLS & Directory Options, and an inline reachability/latency test. Auto-discovers naming contexts, paging support, and subschema from `RootDSE`, and transparently reconnects when idle TCP sessions drop.
- **Multi-Tab Connections & Theme Toggle:** Open multiple directories side by side and switch between **Dark / Light / System** themes.
- **Virtualized 60 fps DIT Tree:** Lazy one-level paged browsing (`PagedResults`), inline filter over loaded nodes, keyboard navigation, and non-expandable Active Directory referral link nodes.
- **Entry Inspector & Binary/AD Decoders:** Lossless `bin_attrs` separation with human-readable decoding for `objectSid`, `objectGUID`, AD `FILETIME` (including `0`/`Max` sentinels), `userAccountControl`, `groupType`, `GeneralizedTime`, X.509 certificate validity + SHA-256 fingerprints, JPEG thumbnails, and automatic `;range=start-end` group expansion (>1,500 members).
- **Schema Browser:** RFC 4512 quote-aware parser with cycle-safe `SUP` inheritance resolution, accurate `MUST` (`*`) and read-only (`🔒`) badges, and searchable virtualized object class / attribute type lists.
- **Live LDIF & Dry-Run Import:** RFC 2849 writer/parser with 76-column folding and Base64 rules. Preview entries and pending edits in real time, export subtrees with operational attributes stripped, and run conflict-checked dry-run LDIF imports with before/after diffs.
- **Subtree Search & Export:** Cancelable streaming searches over Tauri IPC channels with LDAP filter highlighting, saved searches, and CSV/JSON export (with spreadsheet formula-injection protection).
- **Safety-First CRUD & Undo:** New profiles default to **Read-Only Lock**, enforced in Rust (not just the UI). Every mutation (add, modify, rename/move with RFC 4514 escaping, guarded deepest-first recursive delete, LDIF import) records before/after/undo LDIF in SQLite for safe one-click undo.
- **OS Keychain & Fallback Vault:** Credentials are stored in the native OS keychain (Keychain / Credential Manager / Secret Service) with an encrypted SQLite fallback (`ChaCha20Poly1305`) for headless Linux and tiling WMs.

---

## Architecture Overview

```mermaid
flowchart TB
    subgraph UI["Frontend (Svelte 5 + Tailwind CSS v4)"]
        Tree["SidebarTree.svelte\n(Virtualized DIT)"]
        Entry["EntryView / EntryEditor\n(Attribute Grid & Live LDIF)"]
        Palette["CommandPalette.svelte\n(Cmd/Ctrl + K)"]
    end

    subgraph IPC["Tauri v2 IPC (33 allowlisted commands)"]
        Bridge["invoke() & Channel<T>"]
    end

    subgraph Core["Rust Backend (src-tauri/src)"]
        Pool["SessionPool (DashMap)\n+ Auto-Reconnect"]
        Ops["ldap.rs · search.rs · mutate.rs\nldif.rs · import.rs"]
        Meta["ad_codec.rs · schema.rs"]
        Store["storage.rs\n(SQLite WAL + Keyring/ChaCha20)"]
    end

    Dir["Directory Server\n(Active Directory / OpenLDAP / 389ds)"]

    Tree --> Bridge
    Entry --> Bridge
    Palette --> Bridge
    Bridge --> Pool
    Pool --> Ops
    Ops --> Meta
    Ops --> Store
    Pool -- "TCP / StartTLS / LDAPS\n(tls-native + custom CA)" --> Dir
```

See [docs/architecture.md](docs/architecture.md) for sequence diagrams, state machines, and module details.

---

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Cmd/Ctrl + K` | Open Command Palette (actions, connections, recent DNs, saved searches, jump to DN) |
| `Cmd/Ctrl + N` | New connection |
| `Cmd/Ctrl + L` | Toggle Read-Only Lock (unlock requires confirmation) |
| `Cmd/Ctrl + F` | Focus tree filter |
| `Cmd/Ctrl + Shift + F` | Open subtree search drawer |
| `Cmd/Ctrl + Shift + S` | Open schema browser |
| `Cmd/Ctrl + Shift + O` | Toggle operational attributes (`+`) |
| `Cmd/Ctrl + E` | Edit selected entry |
| `Cmd/Ctrl + S` | Save pending edits |
| `Cmd/Ctrl + Shift + E` | Export subtree as LDIF |
| `Cmd/Ctrl + I` | Import LDIF (dry run) |
| `Cmd/Ctrl + Shift + A` | Open audit log & undo drawer |
| `Cmd/Ctrl + Shift + C` | Copy selected DN |
| `Cmd/Ctrl + 1–9` | Switch connection tab |
| `Cmd/Ctrl + Shift + W` | Close active connection tab |
| `F2` / `Delete` / `F5` | Rename/move / Delete / Refresh selected tree node |

---

## Installation

Download the installer for your platform from [GitHub Releases](https://github.com/VinayDighade/DirLite/releases).

### macOS Gatekeeper (Ad-hoc Signed Build)

Community builds are ad-hoc signed without an Apple Developer ID or notarization, so macOS Gatekeeper applies a quarantine attribute and may block the app on first launch. After moving `DirLite.app` to `/Applications`, clear the quarantine flag with:

```bash
xattr -cr /Applications/DirLite.app
```

---

## Quick Start

### Prerequisites
- **Rust** `>= 1.101` (2024 edition)
- **Node.js** `26` LTS (matching CI and `.nvmrc`) and `npm`
- **Linux system packages:** `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libdbus-1-dev`, `libssl-dev`, `pkg-config`, `patchelf`
- **Docker** (optional, for the local OpenLDAP + MegaCorp integration lab)

### Run in Development

```bash
npm ci
npm run tauri dev
```

### Run Checks & Tests

```bash
# Frontend type & Svelte checks
npm run format:check
npm run check
npm run build
npm run test:ui
npm run test:perf

# Rust format, lint, and unit tests
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

### Run Integration Tests (Docker Lab)

```bash
docker compose -f docker-compose.test.yml up -d

cd src-tauri
cargo test --no-fail-fast -- --ignored --test-threads=1
```

---

## Documentation

- [Architecture & Data Flows](docs/architecture.md) — Layered design, reconnect state machine, paging, binary safety, and LDIF import/undo flows.
- [Features & UX Guide](docs/features.md) — Detailed feature behavior, AD/binary decoders, and workflows.
- [Keyboard Shortcuts](docs/shortcuts.md) — Complete shortcut reference for macOS, Windows, and Linux.
- [Security Model](docs/security.md) — Read-Only Lock enforcement, TLS, secrets storage, IPC ACLs, and LDIF/CSV hardening.
- [Development & CI/CD](docs/development.md) — Environment setup, Docker lab, testing, cross-OS builds, and troubleshooting.
- [Release Strategy](docs/releasing.md) — Free distribution, release tags, and platform limitations.
- [Contributing](CONTRIBUTING.md) — Contribution guidelines and verification checklist.

---

## Roadmap

Core LDAP & AD browsing, editing, search, LDIF import/export, audit/undo, and cross-OS CI/CD workflows are complete.

**Post-MVP (Extension Layer — `src-tauri/src/extensions/`):**
- **AI Copilot:** OpenAI-compatible HTTP SSE / local Ollama natural-language → LDAP filter suggestions and LDIF risk summaries (no native C++ ML runtimes).
- **Microsoft Entra ID:** Read-only Microsoft Graph backend implementing the `DirectoryBackend` trait.

*Explicitly deferred:* Kerberos/GSSAPI/SSPI SSO bind, SASL EXTERNAL, server-to-server directory diff, password-change dialogs, LDIF `control:` lines, and LDIF `attr:< file://` URL values.

---

## License

Released under the [MIT License](LICENSE). See the [Release Strategy](docs/releasing.md) for distribution details.
