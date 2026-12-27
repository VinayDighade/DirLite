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

## Branch Naming Convention

Use lowercase kebab-case without external ticket prefixes:

`<type>/<short-kebab-description>` *(optionally `<type>/<issue-number>-<description>` when using GitHub Issues)*

| Prefix | When to Use | Examples |
|---|---|---|
| `feat/` | New user-facing feature | `feat/ad-password-expiry`, `feat/ai-copilot` |
| `ui/` | Visual redesign, theme, icons, layout, UX polish | `ui/workspace-enhancements`, `ui/dark-theme-toggle` |
| `fix/` | Bug fix (broken or unintended behavior) | `fix/tab-close-disconnect` |
| `perf/` | Performance, memory, or startup improvements | `perf/tree-virtualizer-overscan` |
| `refactor/` | Code cleanup with no behavior change | `refactor/split-entry-view-rows` |
| `docs/` | README, docs, shortcuts, comments | `docs/add-shortcuts-guide` |
| `test/` | Unit or Docker integration tests | `test/megacorp-ldif-roundtrip` |
| `chore/` | Tooling, dependencies, CI, build config | `chore/bump-tauri-deps` |

## Commit Message Convention

Use Conventional Commits:

`<type>(<scope>): <imperative summary>`

- **`<type>`:** matches the branch prefixes (`feat`, `ui`, `fix`, `perf`, `refactor`, `docs`, `test`, `chore`).
- **`<scope>` (optional):** lowercase area name — e.g. `tree`, `entry`, `editor`, `search`, `schema`, `ldif`, `audit`, `tabs`, `theme`, `conn`, `ipc`, `ldap`, `storage`, `ci`, `docs`.
- **Summary:** present imperative tense, lowercase, no trailing period, ideally `<= 72` characters.

Examples:
```text
ui(theme): add dark/light/system theme toggle and layered slate palette
ui(tree): color-code semantic icons for domains, OUs, users, and groups
ui(tabs): open saved-connections launcher from the + button
fix(tabs): separate closing a tab from disconnecting the session
feat(search): persist last used search scope per connection
docs(shortcuts): add keyboard shortcut reference guide
```
