# Release Notes Template

> Template for GitHub Releases (`docs/release-notes.md`).
> Keep the title aligned with the tag (`dicta-vX.Y.Z` -> `Dicta X.Y.Z`),
> list real asset sizes and requirements only, and keep license and signing notes explicit.

---

## Dicta X.Y.Z

Short one-line summary of what changed in this release.

### What changed

- **Engine:** summary of native engine, audio or recognition updates.
- **Models:** default model changes, new catalog entries and cache notes.
- **App and CLI:** Windows tray, setup, Linux/macOS CLI or cleanup changes.
- **Notices:** third-party license or attribution updates, if any.

### Downloads

| Platform | File | Size | Notes |
| --- | --- | --- | --- |
| **Windows x64** (tray app) | `Dicta-X.Y.Z-Setup.exe` | `~XX MiB` | Per-user installer, Vulkan or CPU, updates existing installs |
| **Linux x64** (desktop app & CLI) | `Dicta-X.Y.Z-Linux-x64.tar.gz` | `~XX MiB` | Unpack and run `./install.sh`, glibc 2.35+ and ALSA, CPU |
| **macOS arm64** (desktop app & CLI) | `Dicta-X.Y.Z-macOS-arm64.tar.gz` | `~XX MiB` | Unpack and run `./install.sh`, Apple Silicon, Metal + CPU fallback |

### Install and upgrade

- **Windows:** run `Dicta-X.Y.Z-Setup.exe`. Settings, `replacements.txt` and downloaded models in `%LOCALAPPDATA%\Dicta` stay untouched.
- **Linux and macOS:** unpack the archive and run `./install.sh` (installs in `~/.local`; `--uninstall` keeps settings and models).

### Notes

- No administrator rights are needed.
- No model weights are bundled in the packages. Models are downloaded on demand with SHA-256 checks and keep their own licenses.
- Packages are not code-signed yet. Windows may show a SmartScreen warning, and `install.sh` clears the macOS download quarantine flag on its own copy.
- Application code is MIT licensed. See `NOTICE` and `THIRD_PARTY_NOTICES.md`.
