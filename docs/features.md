# Features & UX Guide

DirLite keeps its primary chrome minimal: **Connection Tabs**, the **3-pane workspace** (Tree | Attributes / Live LDIF), the **Read-Only Lock**, the **Command Palette** (`Cmd/Ctrl+K`), and a **Dark / Light / System** theme toggle. Secondary operations live in context menus and keyboard shortcuts.

---

## Unified Start Screen & Quick Switcher

- The **Connections** Start Screen lists saved profiles with environment tags (**`ALL`**, **`LAB`**, **`PROD`**, **`LOCAL`**) and last-used timestamps.
- Navigate and filter quickly from the keyboard using **`↑↓`** to move selection, **`↵`** to connect, and **`/`** to focus the filter input.
- The **Quick Switcher** provides fast switching between open connection tabs and saved profiles without leaving the keyboard.

---

## Connection Management & RootDSE Discovery

- **Unified Connection Modal** with progressive disclosure:
  - Dedicated **Plain**, **StartTLS**, and **LDAPS** transport selector using OS native TLS.
  - Environment tag selector (**`LAB`**, **`PROD`**, **`LOCAL`**).
  - Collapsible **TLS** options (optional **Custom CA (PEM)** per profile for internal corporate CAs, and **Trust self-signed certificates** for local development servers) and collapsible **Directory Options** (custom **Base DN**, page size, etc.).
  - Inline **reachability & latency test** that connects transiently, reports latency, detected vendor info, naming contexts, and Active Directory status, and disconnects immediately.
- Bind using **Anonymous** or **Simple Bind** (`Bind DN` + password stored in the OS keychain).
- On connect, DirLite reads `RootDSE` (`namingContexts`, `subschemaSubentry`, `vendorName`, `vendorVersion`, `supportedControl`, `supportedCapabilities`):
  - Active Directory is detected via capability OID `1.2.840.113556.1.4.800`.
  - Paged results support is detected via control OID `1.2.840.113556.1.4.319`.
  - A custom **Base DN** overrides discovered naming contexts as tree roots.

---

## Virtualized DIT Tree

- Flattened 1-D row array rendered with `@tanstack/svelte-virtual` for smooth 60 fps scrolling with tens of thousands of entries.
- One-level paged expansion (`pageSize` clamped between `50` and `1000`), with inline **Load more…**, loading spinner, truncation warning, and click-to-retry error rows.
- Object-class icons (`domain`, `ou`, `user`, `group`, `computer`, `referral`, `generic`).
- Inline filter box filters loaded RDNs and automatically reveals matching ancestors.
- Full keyboard navigation: `↑`, `↓`, `←`, `→`, `Home`, `End`, `PageUp`, `PageDown`, `Enter`, `Space`, `F2`, `Delete`, `F5`, and `Shift+F10` / `ContextMenu`.

---

## Entry Inspector & Active Directory Codecs

The inspector provides a virtualized **Attributes** tab and a **Live LDIF** tab:

| Decoder | Attributes | Output |
|---|---|---|
| **Windows SID** | `objectSid` | `S-1-5-21-...` (validates `sub_auth_count <= 15`) |
| **Windows GUID** | `objectGUID` | Mixed-endian canonical UUID string |
| **AD FILETIME** | `pwdLastSet`, `lastLogonTimestamp`, `accountExpires`, `badPasswordTime`, `lockoutTime`, `lastLogon`, `lastLogoff`, `msDS-UserPasswordExpiryTimeComputed` | UTC timestamp or `0` / `Never Expires` sentinel |
| **UAC Flags** | `userAccountControl`, `msDS-User-Account-Control-Computed` | Numeric value + decoded flag names |
| **Group Type** | `groupType` | Security/Distribution + scope flags |
| **GeneralizedTime** | `whenCreated`, `createTimestamp`, `modifyTimestamp`, etc. | Formatted UTC timestamp |
| **X.509 Certificate** | `userCertificate`, `cACertificate` | Validity dates + SHA-256 fingerprint |
| **Images** | `jpegPhoto`, `thumbnailPhoto` | Inline thumbnail (up to 512 KB) + byte size |
| **AD Ranged Attrs** | `member;range=0-1499`, etc. | Automatically loops to fetch all slices |

Each value provides **Copy** (decoded text) and **Raw** (original value, or Base64 for binary values).

---

## Schema Browser (`Cmd/Ctrl+Shift+S`)

- Parses `objectClasses` and `attributeTypes` with a quote-aware RFC 4512 tokenizer (no fragile regexes).
- Resolves inherited `MUST` and `MAY` attributes across the entire `SUP` chain with cycle protection.
- Entry inspector marks required attributes with `*` and non-user-modifiable / operational / binary attributes with a lock icon (`🔒`).
- Searchable virtualized lists for both object classes and attribute types, plus manual reload from the server.

---

## Inline Editing, CRUD & Safe Delete

- **Read-Only Lock (`Cmd/Ctrl+L`):** Enabled by default on new profiles. Unlocking requires a confirmation dialog naming the connection.
- **Inline Editing (`Cmd/Ctrl+E`):** Edit text values, add/remove values (respects `SINGLE-VALUE`), add attributes suggested from schema `MUST`/`MAY`, and prevent emptying existing `MUST` attributes. Includes a debounced **Pending changes (LDIF)** tab. Saves send `replace` modifications only for changed attributes.
- **New Entry:** Composes and escapes RDNs in Rust (RFC 4514), suggests schema `MUST` attributes, and shows a live DN + LDIF preview.
- **Rename / Move (`F2`):** Uses LDAP `ModifyDN` with escaped new RDN, optional `newSuperior`, and configurable `deleteOldRdn`.
- **Guarded Recursive Delete (`Delete`):** Counts the subtree first. Deleting more than 1 entry requires typing the exact entry count. Deletion runs deepest-first and aborts if the subtree count changed since confirmation.

---

## Subtree Search & Export (`Cmd/Ctrl+Shift+F`)

- Bottom search drawer with base DN, scope (`base` / `oneLevel` / `subtree`), syntax-highlighted LDAP filter, attribute list, and max results limit (default `10,000`, cap `100,000`).
- Results stream in batches over a Tauri IPC channel into a virtualized table.
- **Cancel** aborts the active stream and sends LDAP `abandon`.
- Export results to **CSV** (RFC 4180 + formula-injection protection) or **JSON** via a Rust-side save dialog.
- Save and re-run searches per connection (also accessible from `Cmd/Ctrl+K`).

---

## LDIF Export, Dry-Run Import & Audit Undo

- **Export LDIF (`Cmd/Ctrl+Shift+E`):** Streams entry or subtree records to disk with operational attributes stripped and 76-column RFC 2849 folding.
- **Dry-Run Import (`Cmd/Ctrl+I`):** Parses the chosen LDIF file, prefetches current server state for every referenced DN, simulates operations in order, detects conflicts (exists/missing, protected attributes, duplicate/absent values, rename collisions), and displays before/after/change LDIF diffs. Toggle **Skip conflicting records** to apply only clean changes.
- **Audit Log & Undo (`Cmd/Ctrl+Shift+A`):** Stores every write in SQLite with timestamp, operation, target DN, diff LDIF, before/after LDIF, and inverse undo LDIF. Undo verifies the entry has not changed since the audited write before applying the inverse. *(Note: on Active Directory, undoing a delete re-creates the entry with a new `objectSid`/`objectGUID`.)*
