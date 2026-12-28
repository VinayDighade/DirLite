# Development & CI/CD Guide

## Prerequisites

| Tool | Version |
|---|---|
| Rust (`rustup`) | `1.101` (2024 edition) |
| Node.js | `26` LTS, matching .nvmrc and CI |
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
npm ci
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
npm run format:check
npm run check
npm run build
npm run test:ui
npm run test:perf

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
| **MegaCorp** (`osixia/openldap:1.5.0`) | `22389` | `22636` | `cn=admin,dc=megacorp,dc=example` | `admin` |

### Start the Lab
```bash
docker compose -f docker-compose.test.yml up -d --wait
docker compose -f docker-compose.test.yml ps
```


### Run All Integration Tests
```bash
cd src-tauri
cargo test --no-fail-fast -- --ignored --test-threads=1
```

To run only the expanded functional coverage from the repository root

```bash
cargo test --manifest-path src-tauri/Cargo.toml --test it_expanded_functional -- --ignored --test-threads=1
```

The expanded tests cover simultaneous connections, concurrent and empty searches, Unicode and multiline LDIF round trips, paging boundaries, multi-value edits, subtree renames and moves, and exports across multiple pages. They create uniquely named entries in the local OpenLDAP lab and remove them after successful runs.

The separate `it_server_restart` test creates and restarts its own temporary Docker container, checks that browsing reconnects, and removes the container afterward. Run it independently with

```bash
cargo test --manifest-path src-tauri/Cargo.toml --test it_server_restart -- --ignored --test-threads=1
```

### Native desktop acceptance tests

The optional WebDriver runner exercises connection tabs, tree filtering, search navigation, opening and cancelling the entry editor, refresh, the command palette, and schema browsing. It uses the two local Docker lab directories and creates temporary connection profiles with the lab's default credentials. It removes those profiles and their stored passwords on exit. The runner does not modify directory entries.

Build the separate E2E application from the repository root

```bash
docker compose -f docker-compose.test.yml up -d --wait
npm run tauri -- build --debug --no-bundle --features tauri/custom-protocol --config src-tauri/tauri.e2e.conf.json
```

Install `tauri-driver` with `cargo install tauri-driver --locked` and make the platform WebDriver available on PATH. Windows requires a matching `msedgedriver` for the installed WebView2 runtime. Linux requires `WebKitWebDriver` and a graphical session. The standalone driver does not support macOS.

Start `tauri-driver` in one terminal, then run `npm run test:desktop` in another. Set `DIRLITE_E2E_APP` if the application binary is elsewhere or `DIRLITE_WEBDRIVER_URL` if the driver uses a different URL. The E2E build has a separate application identifier. If a run is interrupted, remove any leftover profiles whose names begin with `DirLite E2E` from the E2E app.

Desktop acceptance tests are currently local and opt-in. The CI integration job runs the Rust integration tests, including the restart test.

Stop and clean up lab volumes:
```bash
docker compose -f docker-compose.test.yml down -v
```

---

## Application Icons

The source artwork is [app-icon.svg](../app-icon.svg). It depicts a blue folder and directory tree on a dark background. Tauri uses the generated desktop assets in `src-tauri/icons/`, as listed in `src-tauri/tauri.conf.json`.

To regenerate the platform assets from the repository root, run

```bash
npm run tauri -- icon app-icon.svg
```

Review the generated files before committing. UI controls and tree icons use `@lucide/svelte` components in the Svelte source.

## Continuous Integration (`.github/workflows/ci.yml`)

Every push to `main` and every pull request runs the following. Frontend builds use Node.js 26, with `actions/checkout@v7` and `actions/setup-node@v7`.
1. **`frontend`:** `npm ci`, `npm run check`, `npm run build`
2. **`rust` (Ubuntu, macOS, Windows):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`
3. **`integration`:** starts `docker-compose.test.yml` and executes `cargo test -- --ignored --test-threads=1`

---

## Release Builds

The release workflow builds draft GitHub releases for version tags. Windows x64, Linux x64, and Apple Silicon macOS are the release targets. Installer size checks run before the draft is created.

See [Release Strategy](releasing.md) for the platform matrix, release steps, and distribution limitations.

---

## Troubleshooting

| Symptom | Cause / Fix |
|---|---|
| `frontendDist "../dist" doesn't exist` during `cargo check` | Run `npm run build` once before `cargo check` |
| OpenLDAP seed entries missing | Seed runs only on first container start; run `docker compose -f docker-compose.test.yml down -v && up -d` |
| `TLS handshake failed` on AD LDAPS | Add your corporate CA PEM in the connection settings or install it in the OS trust store |
| `Invalid credentials (49): data 52e` | Wrong AD password (`52e`), expired (`532`), disabled (`533`), or locked (`775`) |
| Stored password unreadable after env change | Re-enter the password in the connection settings (re-saves to keyring/vault) |
| Ports `20389` / `22389` already in use | Stop the conflicting service or update `docker-compose.test.yml` and `src-tauri/tests/common/mod.rs` |
