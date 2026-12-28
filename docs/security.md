# Security Model

DirLite is built for production directory administration where accidental writes, leaked credentials, or malformed directory data carry real operational risk.

---

## 1. Backend-Enforced Read-Only Lock

- New connection profiles default to `readOnly: true`.
- Unlocking in the UI requires an explicit confirmation dialog naming the target connection.
- **Enforcement lives in Rust:** every mutating operation (`modify`, `add`, `delete`, `moddn`, recursive delete, LDIF import apply, and undo) checks `profile.read_only` in `SessionPool::with_write` / `ensure_writable` and returns `DirError::ReadOnlyViolation` before sending anything to the server.
- Operational and `NO-USER-MODIFICATION` attributes are rejected in Rust on write and stripped from default LDIF exports.

---

## 2. Transport Security (Native TLS)

- Uses `ldap3` with `tls-native` (**SChannel** on Windows, **SecureTransport** on macOS, **OpenSSL** on Linux), automatically trusting enterprise Root CAs deployed via GPO/MDM.
- Supports per-profile **Custom CA (PEM)** and an opt-in **Trust self-signed certificates** toggle labeled for development servers only.
- Connection attempts time out after **10 seconds**; individual LDAP operations time out after **30 seconds**.

---

## 3. Secrets Hygiene

- Bind passwords are stored in the native OS keyring under service name `dev.dirlite.desktop`.
- On headless Linux, WSL2, or tiling window managers without a D-Bus Secret Service, secrets fall back transparently to an encrypted SQLite vault using **`ChaCha20Poly1305`**, keyed by a per-installation random 256-bit `dirlite.vault.key` (mode `0600` on Unix), binding `secret_key` as AEAD Associated Data (AAD), and using volatile memory zeroization on drop.
- Passwords are **never** returned to the webview, prefilled in forms, logged, written into audit records, or included in LDIF exports or error messages.

---

## 4. Tauri IPC & Filesystem Hardening

- **Strict Command Allowlist:** Only the 33 DirLite commands declared in `src-tauri/build.rs` and `src-tauri/capabilities/default.json` are callable from the webview.
- **Zero Webview Filesystem/Dialog/Shell Permissions:** No `fs:`, `dialog:`, or `shell:` capabilities are granted to the webview. File pickers and file reads/writes are executed strictly from Rust via `tauri_plugin_dialog::DialogExt`.
- **Server-Side Import Plans:** `import_ldif_dry_run` stores parsed plans in Rust memory (`ImportPlans`). `import_ldif_apply` accepts only a `planId` — the webview cannot inject arbitrary LDIF records between preview and apply.
- **Strict CSP:** Production Content Security Policy in `src-tauri/tauri.conf.json`:
  ```text
  default-src 'self'; connect-src ipc: http://ipc.localhost; img-src 'self' data:; style-src 'self' 'unsafe-inline'
  ```

---

## 5. Data & Protocol Hardening

- **Binary Separation:** Known-binary and binary-syntax attributes are never coerced to lossy UTF-8; they remain `RawValue::Binary(Vec<u8>)` and are Base64-encoded in LDIF.
- **RFC 4514 DN Safety:** DNs are never split with `.split(',')`; RDN builders escape special characters with `ldap3::dn_escape` in Rust.
- **LDIF Parser Restrictions:** `attr:< file://...` URL references and `control:` lines are explicitly rejected to prevent local file exfiltration and unexpected server controls.
- **CSV Formula-Injection Protection:** Exported CSV cells beginning with `=`, `+`, `-`, `@`, `|`, `\t`, or `\r` (including leading whitespace/newlines before `=`, `+`, `-`, `@`, or `|`) are prefixed with `'`.
- **No Blind Write Retries:** If a write fails ambiguously (`Io`, `ResultRecv`, `EndOfStream`, `Timeout`), DirLite does **not** retry it automatically and surfaces `writeOutcomeUnknown` so the operator can refresh before retrying.
- **No Unbounded Loops:** AD `;range=` loops stop on non-advancing ranges; schema `SUP` traversal tracks a `visited` set against cycles; SID decoding enforces `sub_auth_count <= 15`.
- **Panic Strategy:** Release builds keep `panic = "unwind"` so a malformed server response fails one command instead of crashing the application.
