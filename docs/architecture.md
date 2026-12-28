# Architecture & Data Flows

DirLite is a single-crate **Tauri v2 + Rust (2024 edition) + Svelte 5 + Tailwind CSS v4** desktop application. Keeping the backend in one crate (`src-tauri/`) with focused modules avoids unnecessary workspace overhead while keeping clear boundaries between IPC, core LDAP logic, storage, and future extensions.

---

## 1. High-Level Layered Architecture

```mermaid
flowchart TB
    subgraph FE["Frontend (Svelte 5 Runes + Tailwind v4)"]
        App["App.svelte\n(Tabs, Lock, Shortcuts)"]
        Tree["SidebarTree.svelte\n(@tanstack/svelte-virtual)"]
        Inspector["EntryView / EntryEditor\n(2-Col Grid + Live LDIF)"]
        Tools["SearchDrawer · SchemaModal\nCommandPalette · AuditDrawer\nLdifImportModal · CRUD Modals"]
        State["state.svelte.ts + ipc.ts"]
    end

    subgraph IPC["IPC Layer (src-tauri/src/commands/)"]
        Cmds["33 allowlisted #[tauri::command] handlers\nconnection · browser · preview · schema_info\nsearch · editor · transfer · error"]
    end

    subgraph Core["Core Layer (zero Tauri / zero AI dependencies)"]
        Ldap["ldap.rs\n(SessionPool, reconnect, RootDSE, paging, guarded modify)"]
        Search["search.rs\n(cancelable streaming search & LDIF export)"]
        Mutate["mutate.rs\n(add, delete, ModDN, recursive delete, apply, undo)"]
        Import["import.rs\n(pure dry-run planner & undo inversion)"]
        Ldif["ldif.rs\n(hand-written RFC 2849 writer & parser)"]
        Schema["schema.rs\n(RFC 4512 tokenizer & cycle-safe SUP resolver)"]
        Codec["ad_codec.rs\n(SID, GUID, FILETIME, UAC, groupType, X.509)"]
        Storage["storage.rs\n(SQLite WAL + OS keyring / ChaCha20Poly1305)"]
    end

    subgraph Ext["Extension Seam (src-tauri/src/extensions/)"]
        Traits["DirectoryContext · DirectoryBackend · CopilotExtension"]
    end

    Target["Directory Server\n(Active Directory / OpenLDAP / 389ds)"]

    App --> State
    Tree --> State
    Inspector --> State
    Tools --> State
    State -- "invoke() / Channel<T>" --> Cmds
    Cmds --> Ldap
    Cmds --> Search
    Cmds --> Mutate
    Cmds --> Storage
    Mutate --> Import
    Mutate --> Ldap
    Import --> Ldif
    Search --> Ldap
    Search --> Ldif
    Ldap --> Schema
    Ldap --> Codec
    Ldap -. "implements" .-> Traits
    Ldap -- "TCP / StartTLS / LDAPS\n(tls-native + optional CA PEM)" --> Target
```

---

## 2. Connection Lifecycle & Auto-Reconnect

Enterprise firewalls and Active Directory drop idle TCP connections (`MaxConnIdleTime` defaults to 15 minutes). `SessionPool` stores sessions in a `DashMap<ConnId, LdapSession>`, clones `ldap3::Ldap` and `Arc<ConnectionProfile>` out of the map before any `.await` (never holding locks across async points), and recovers transparently:

```mermaid
flowchart TD
    Req["UI Request\n(e.g. fetch_children)"] --> Get["get_session(conn_id)\nclone handle & drop DashMap guard"]
    Get -- "missing" --> NotConn["CmdError { kind: 'notConnected' }"]
    Get -- "found" --> Closed{"ldap.is_closed()?"}
    Closed -- "yes" --> Reconn["reconnect(conn_id, generation)\nper-connection async mutex"]
    Closed -- "no" --> Exec["Execute LDAP op (30 s timeout)"]
    Reconn --> Exec

    Exec -- "Success" --> Ok["Return result"]
    Exec -- "READ: Io / OpSend / ResultRecv / EndOfStream" --> ReconnRead["Reconnect once"] --> RetryRead["Retry read once"] --> Ok
    Exec -- "READ: Timeout" --> Probe["Probe RootDSE (5 s timeout)"]
    Probe -- "OK (server slow)" --> TimeoutErr["Return Timeout error"]
    Probe -- "Fail" --> ReconnRead

    Exec -- "WRITE: OpSend\n(never left client)" --> ReconnWrite["Reconnect & re-check read-only"] --> RetryWrite["Retry write once"]
    Exec -- "WRITE: Io / ResultRecv / EndOfStream / Timeout\n(may have reached server)" --> Unknown["Best-effort reconnect\nCmdError { kind: 'writeOutcomeUnknown' }"]
```

---

## 3. Lazy-Loading Virtualized DIT Tree

```mermaid
sequenceDiagram
    participant UI as SidebarTree.svelte
    participant IPC as ipc.ts
    participant Cmd as commands/browser.rs
    participant Pool as ldap.rs (SessionPool)
    participant Dir as Directory Server

    UI->>IPC: click expand ▶
    IPC->>Cmd: invoke("fetch_children", { connId, parentDn, cookie: null })
    Cmd->>Pool: fetch_children(...)
    Pool->>Dir: SearchRequest (OneLevel) + PagedResults(size, "")
    Dir-->>Pool: entries + referrals + Done(cookie)
    Pool-->>Cmd: PageResult { nodes, nextCookie (b64), hasMore }
    Cmd-->>IPC: PageResult
    IPC-->>UI: re-flatten 1-D TreeRow[] (only ~35 DOM rows mounted)

    UI->>IPC: click "Load more…"
    IPC->>Cmd: invoke("fetch_children", { connId, parentDn, cookie })
    Cmd->>Pool: decode & resend cookie
    Pool->>Dir: next page until cookie empty
```

- Referrals (`ResultEntry::is_ref()`) are converted to non-expandable link nodes without calling `SearchEntry::construct` (which panics on referrals).
- `hasSubordinates` / `numSubordinates` drive the expand chevron when advertised; on AD (which omits them), nodes assume expandable until an empty query clears the chevron.

---

## 4. Entry Read Pipeline (Binary Safety & AD Range Loop)

```mermaid
flowchart LR
    Read["Scope::Base search\nattrs=['*'] (+ '+' when operational enabled)"] --> Split["Separate bin_attrs vs attrs"]
    Split --> Coerce["Known-binary & binary-syntax attrs\nin attrs -> RawValue::Binary(into_bytes)"]
    Coerce --> Range["parse_ad_range(name)\ne.g. member;range=0-1499"]
    Range -- "next start exists" --> Loop["Fetch member;range=1500-*\nuntil end marker ';range=N-*'"]
    Loop --> Merge["Case-insensitive merge\n+ operational/readonly/MUST flags"]
    Range -- "complete" --> Merge
    Merge --> Enrich["ad_codec::enrich_attributes\n(SID, GUID, FILETIME, UAC, groupType,\nGeneralizedTime, X.509, JPEG)"]
    Enrich --> Out["Sorted Vec<LdapAttribute> -> EntryView.svelte"]
```

---

## 5. LDIF Dry-Run Import, Apply & Undo

```mermaid
flowchart TD
    Pick["User triggers Cmd/Ctrl+I"] --> Dialog["Rust opens file picker (DialogExt)\nWebview never sees a filesystem path"]
    Dialog --> Parse["ldif::parse(file)\nRFC 2849 unfold, base64, comments, changes"]
    Parse --> Fetch["Prefetch snapshots for every referenced DN\n(including ModifyDN targets)"]
    Fetch --> Plan["import::plan(records, snapshots, is_protected)\nSimulates changes in order on overlay\nComputes conflicts + before/after/undo LDIF"]
    Plan --> Store["Store plan server-side (ImportPlans map)\nReturn ImportPlanView to modal"]
    Store --> Apply["User reviews diff & clicks Apply"]
    Apply --> Exec["import_ldif_apply(planId, skipConflicts)\nRead-only check -> execute -> SQLite audit_log row"]
    Exec --> Undo["AuditDrawer -> undo_audit(id)\nVerify entry unchanged -> run inverse LDIF\nRecord 'UNDO' row & mark original undone"]
```

---

## 6. Repository Layout

```text
dirlite/
├── .github/workflows/
│   ├── ci.yml                 # Frontend check/build, rustfmt, clippy, unit & Docker integration tests
│   └── release.yml            # Cross-OS release builds, signing & 15 MB installer budget
├── docs/                      # Public product, architecture, security & dev documentation
├── src/                       # Svelte 5 frontend (TypeScript, Tailwind CSS v4)
│   ├── App.svelte             # Unified 3-pane shell, tabs, lock, shortcuts & modals
│   ├── main.ts                # Vite entrypoint
│   ├── app.css                # Tailwind v4 theme & component classes
│   └── lib/
│       ├── types.ts           # TypeScript mirrors of Rust IPC DTOs
│       ├── ipc.ts             # Typed invoke() & Channel wrappers (@tauri-apps/api/core)
│       ├── util.ts            # Fuzzy scoring, Base64, CSV formula guard, shortcut helpers
│       ├── state.svelte.ts    # Svelte 5 rune workspace & flattened TreeModel
│       └── components/        # Virtualized tree, inspector, editor, search, schema, palette, modals
├── src-tauri/
│   ├── Cargo.toml             # Single Rust crate (2024 edition, rust-version 1.101)
│   ├── build.rs               # AppManifest command list for capability ACLs
│   ├── tauri.conf.json        # Window, CSP & cross-OS bundle settings
│   ├── capabilities/
│   │   └── default.json       # Least-privilege window permissions (DirLite commands only)
│   ├── src/
│   │   ├── lib.rs             # Tauri builder, managed state & command registration
│   │   ├── main.rs            # Desktop binary entrypoint
│   │   ├── models.rs          # Shared serde IPC DTOs
│   │   ├── ldap.rs            # SessionPool, auto-reconnect, RootDSE, paging, guarded modify
│   │   ├── search.rs          # Cancelable streaming search & LDIF export
│   │   ├── mutate.rs          # Add, delete, ModDN, recursive delete, apply & undo orchestration
│   │   ├── import.rs          # Pure dry-run planner & undo inversion
│   │   ├── ldif.rs            # Hand-written RFC 2849 writer & parser
│   │   ├── schema.rs          # RFC 4512 lexical tokenizer & cycle-safe SUP resolver
│   │   ├── ad_codec.rs        # Active Directory & binary decoders + minimal X.509 DER reader
│   │   ├── storage.rs         # SQLite WAL profiles/audit/saved searches + keyring/fallback vault
│   │   ├── extensions/mod.rs  # Post-MVP extension traits (DirectoryContext, DirectoryBackend, Copilot)
│   │   └── commands/          # Thin Tauri IPC wrappers & CmdError mapping
│   └── tests/                 # Docker integration test suites (Phases 1–4)
├── testdata/openldap-seed/    # Seed LDIF for local OpenLDAP lab
├── docker-compose.test.yml    # Local OpenLDAP (:20389) + MegaCorp (:22389) lab
├── app-icon.svg               # Source icon for Tauri icon generation
├── package.json
├── svelte.config.js           # runes: true enforced globally
├── tsconfig.json
└── vite.config.ts
```

---

## 7. Key Design Decisions

| Topic | Decision | Reason |
|---|---|---|
| Crate layout | Single crate in `src-tauri/` | Avoids workspace complexity for a lightweight desktop app |
| TLS stack | `ldap3` with `tls-native` (+ optional PEM CA) | Inherits enterprise Root CAs pushed via GPO/MDM |
| Local AI (Phase 5) | OpenAI-compatible HTTP SSE only (no `llama-cpp-2`) | Keeps installers under 15 MB and avoids CMake/CUDA builds |
| Attribute values | `RawValue::Text(String) \| RawValue::Binary(Vec<u8>)` | Lossless binary handling |
| LDIF / X.509 | Hand-written RFC 2849 & minimal DER walker | Zero extra dependencies, fully unit-tested |
| File I/O | Rust-side `DialogExt` + Rust file reads/writes | Webview never chooses arbitrary filesystem paths |
| Icons | `@lucide/svelte` | Consistent rendering across macOS, Windows, and Linux |
