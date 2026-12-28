# Security Policy

## Supported Versions

| Version | Supported |
|---|---|
| `0.1.x` | Yes |

Only the latest release in a supported series receives security fixes.

## Reporting a Vulnerability

Please report undisclosed vulnerabilities privately using GitHub Private Vulnerability Reporting:

<https://github.com/VinayDighade/DirLite/security/advisories/new>

- **Do not open public GitHub issues** for undisclosed security vulnerabilities.
- Include reproduction steps, affected version, OS/platform, and potential impact.
- **Acknowledgment timeline:** best-effort; as a community-maintained project, we aim to acknowledge reports within a few days and coordinate fixes before public disclosure.

## Security Model Summary

- **Credential Storage:** Bind passwords are stored in the native OS keyring (`dev.dirlite.desktop`). Where no OS keyring is available, DirLite falls back to an encrypted SQLite vault (`ChaCha20Poly1305`) using a per-install random `dirlite.vault.key`, `secret_key` AEAD Associated Data (AAD), and volatile memory zeroization on drop.
- **Rust-Enforced Read-Only Lock:** New profiles default to read-only; all mutating commands check `profile.read_only` in Rust before issuing any LDAP write.
- **Minimal Tauri IPC Surface:** Zero webview `fs`, `shell`, or `dialog` permissions; only the 33-command Tauri allowlist is exposed to the frontend.
- **Directory & Export Hardening:** Non-chasing LDAP referrals, LDIF external URL (`attr:< file://...`) and `control:` rejection, RFC 4514 DN escaping, and CSV formula-injection guards.

For full architectural details, see [docs/security.md](docs/security.md).
