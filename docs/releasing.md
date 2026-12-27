# Release Strategy

DirLite uses GitHub Releases for distribution. The release workflow builds Windows x64, Linux x64, and Apple Silicon macOS.

## Platforms

| Platform | Assets |
|---|---|
| Windows x64 | NSIS .exe, .msi |
| Linux x64 | .deb, .rpm, .AppImage |
| macOS Apple Silicon | .dmg |

Intel Macs and Windows ARM64 are outside the current release matrix. The default release does not require a paid Apple Developer membership. Without Apple Developer ID and notarization, macOS may warn users or prevent normal opening of downloaded builds. Windows may also display publisher warnings for unsigned installers. Explain these limitations in release notes.

## Publish a release

1. Merge the intended changes into main and wait for CI to pass.
2. Update the version in package.json, src-tauri/Cargo.toml, and src-tauri/tauri.conf.json. Keep lockfiles in sync.
3. Create and push a matching tag such as v0.1.0-beta.1 or v0.1.0.
4. Wait for the Release workflow. Each platform checks its installers before uploading temporary workflow artifacts. The draft release is created only after all builds pass.
5. Review the draft assets, test the installers, and add release notes with known limitations.
6. Publish the draft manually when ready.

Tags containing a hyphen are marked as prereleases. AppImage is exempt from the 15 MiB installer limit.

## Manual runs

Open Actions, then Release, then Run workflow. Select the branch or tag to build. The workflow derives the release tag from the Tauri version. If that tag already exists, it must point to the selected commit. A published release is left untouched.

## Cost

Standard GitHub-hosted runners are free for public repositories. Private repositories have plan-based allowances and may incur charges beyond them. Check your account's usage limits before running releases.
