# Contributing to DirLite

Thanks for contributing! Please follow these guidelines to keep DirLite fast, safe, and easy to maintain.

## Engineering Rules

- **Single crate:** Keep backend code organized as modules inside `src-tauri/src/` rather than adding workspace crates.
- **No heavy C++ ML dependencies:** `llama-cpp-2` and similar native ML runtimes are not used.
- **Svelte 5 Runes only:** Use `$state`, `$derived`, `$effect`, and `$props` (`runes: true` is enforced in `svelte.config.js`).
- **Tauri v2 IPC:** Use `@tauri-apps/api/core` (`invoke`, `Channel`). Every new command must be registered in `src-tauri/src/lib.rs`, `src-tauri/build.rs`, and `src-tauri/capabilities/default.json`.
- **Never hold `DashMap` or `arc_swap` guards across `.await`.** Clone handles out synchronously before awaiting.
- **Backend safety:** Every write must go through `SessionPool::with_write` so the Read-Only Lock and protected-attribute checks are enforced in Rust.
- **Never weaken or delete tests** to make a change pass.

## Before Opening a PR

1. `npm run check` (0 errors)
2. `npm run build`
3. `cd src-tauri && cargo fmt --check`
4. `cargo clippy --all-targets -- -D warnings`
5. `cargo test`
6. For LDAP changes: run the Docker integration tests (`cargo test --no-fail-fast -- --ignored --test-threads=1`).

See [docs/development.md](docs/development.md) for full setup instructions.
