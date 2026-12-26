# Development & CI/CD Guide

## Prerequisites

| Tool | Minimum Version |
|---|---|
| Rust (`rustup`) | `1.94` (2024 edition) |
| Node.js | `20.19` |
| npm | Bundled with Node |
| Docker + Compose v2 | Optional (for integration tests) |

### Linux System Dependencies (Ubuntu / Debian)
```bash
sudo apt-get update
sudo apt-get install -y \
  libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev \
  librsvg2-dev \
  libdbus-1-dev \
  libssl-dev \
  pkg-config \
  patchelf
```

---

## Local Development

```bash
npm install
npm run tauri dev
```

Frontend-only iteration:
```bash
npm run dev       # Vite dev server on http://localhost:1420
npm run check     # svelte-check + TypeScript
npm run build     # Production frontend bundle to dist/
```

---

## Verification Commands

Always run these before opening a pull request:

```bash
# Frontend
npm run check
npm run build

# Backend (note: dist/ must exist for tauri::generate_context!)
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

---

## Docker Integration Lab

`docker-compose.test.yml` launches two local directories:

| Server | LDAP Port | LDAPS Port | Bind DN | Password |
|---|---|---|---|---|
| **OpenLDAP** (`osixia/openldap:1.5.0`) | `20389` | `20636` | `cn=admin,dc=corp,dc=local` | `admin` |
| **389ds** (`389ds/dirsrv:3.1`) | `21389` | `21636` | `cn=Directory Manager` | `admin` |

### Start the Lab
```bash
docker compose -f docker-compose.test.yml up -d
docker compose -f docker-compose.test.yml ps
```

If 389ds does not yet advertise the `dc=corp,dc=local` backend suffix:
```bash
docker exec dirlite-389ds dsconf localhost backend create --suffix "dc=corp,dc=local" --be-name userRoot --create-suffix
```

### Run All Integration Tests (Phases 1–4)
```bash
cd src-tauri
cargo test --no-fail-fast -- --ignored --test-threads=1
```

Stop and clean up lab volumes:
```bash
docker compose -f docker-compose.test.yml down -v
```

---

## Continuous Integration (`.github/workflows/ci.yml`)

Every push to `main` and every pull request runs:
1. **`frontend`:** `npm ci`, `npm run check`, `npm run build`
2. **`rust` (Ubuntu, macOS, Windows):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`
3. **`integration`:** starts `docker-compose.test.yml` and executes `cargo test -- --ignored --test-threads=1`

---

## Release Builds & Signing

`.github/workflows/release.yml` builds draft GitHub releases on `v*` tags (or manual `workflow_dispatch`):
- **macOS:** Universal (`aarch64` + `x86_64`) `.app` / `.dmg`
- **Windows:** `x64` and `arm64` `.msi` / `.exe` (NSIS)
- **Linux:** `.deb`, `.rpm`, `.AppImage`

A size-budget check enforces **< 15 MB** for `.dmg`, `.msi`, `.exe`, `.deb`, and `.rpm` (`.AppImage` is exempt because it bundles its runtime).

### Signing Secrets
- **macOS notarization:** `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`.
- **Windows code signing:** configure `bundle.windows.certificateThumbprint` (or `signCommand`) in `src-tauri/tauri.conf.json`.

---

## Troubleshooting

| Symptom | Cause / Fix |
|---|---|
| `frontendDist "../dist" doesn't exist` during `cargo check` | Run `npm run build` once before `cargo check` |
| `389ds` returns `rc=32 No such object` on root add | Create the backend suffix with `dsconf localhost backend create --suffix "dc=corp,dc=local" --be-name userRoot --create-suffix` |
| OpenLDAP seed entries missing | Seed runs only on first container start; run `docker compose -f docker-compose.test.yml down -v && up -d` |
| `TLS handshake failed` on AD LDAPS | Add your corporate CA PEM in the connection settings or install it in the OS trust store |
| `Invalid credentials (49): data 52e` | Wrong AD password (`52e`), expired (`532`), disabled (`533`), or locked (`775`) |
| Stored password unreadable after env change | Re-enter the password in the connection settings (re-saves to keyring/vault) |
| Ports `20389` / `21389` already in use | Stop the conflicting service or update `docker-compose.test.yml` and `src-tauri/tests/common/mod.rs` |
