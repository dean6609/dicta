## Dicta 0.6.0

Native desktop apps for Linux and macOS, hardware-aware Cohere Transcribe 2 defaults with dynamic Vulkan VRAM filtering, lower dictation latency with deeper `transcribe.cpp 0.6.0` integration, and a smaller Windows installer.

### What changed

- **Desktop apps for Linux and macOS:** added a native Linux desktop tray (`StatusNotifierItem` / `dbusmenu`), X11 `Ctrl + Space` and Wayland `dicta --toggle`, XTest / `wtype` / `ydotool` / clipboard-safe paste, Unix socket IPC and XDG autostart, plus a native macOS Apple Silicon menu bar app (`NSStatusItem`, `Option + Space`, floating indicator, `NSPasteboard` snapshot/restore + `Cmd + V` with Accessibility and LaunchAgent), with zero new Rust crates and no web runtime.
- **Models and hardware filtering:** introduced hardware-aware defaults recommending **Cohere Transcribe 2 (`Q8_0`)** on Vulkan/Metal GPUs with enough VRAM and **Cohere Transcribe 2 Nano (`Q8_0`)** on CPU-only or constrained GPUs. Dynamic Vulkan VRAM probing filters incompatible oversized models from setup and model pickers while preserving existing cached models and the 78-model catalog.
- **Engine, latency and cleanup:** caches the FFT audio resampler across utterances, skips hot-path VAD unless metrics are enabled, wakes the UI immediately on worker/paste completion, keeps the model loaded across `Escape` cancels, and wires `transcribe.cpp 0.6.0` features (`TRANSCRIBE_TIMESTAMPS_NONE`, native `CLEAN`/`VERBATIM` transcript style, `replacements.txt` vocabulary biasing and partial-output rescue). Expanded Spanish/English filler (`eh`/`uh`/`um`), stutter and Unicode word-replacement cleanup.
- **Windows setup, tray and footprint:** streamlined the Setup UI and tray menu (`Models` submenu, shortcut label, Start with Windows off by default, fixed menu-dismiss focus/cancel bug); size-optimized release builds and a deduplicated installer stub shrink `Dicta-0.6.0-Setup.exe` to `~56 MiB`.

### Downloads

| Platform | File | Size | Notes |
| --- | --- | --- | --- |
| **Windows x64** (tray app) | `Dicta-0.6.0-Setup.exe` | `~56 MiB` | Per-user installer, `Ctrl + Space` dictation, Vulkan or CPU, updates existing installs |
| **Linux x64** (desktop app & CLI) | `Dicta-0.6.0-Linux-x64.tar.gz` | `~9.5 MiB` | Unpack and run `./install.sh`, X11 `Ctrl + Space` / Wayland `dicta --toggle` & `dicta --record`, glibc 2.35+ and ALSA, CPU |
| **macOS arm64** (desktop app & CLI) | `Dicta-0.6.0-macOS-arm64.tar.gz` | `~3.2 MiB` | Unpack and run `./install.sh`, menu bar `Option + Space` & `dicta --record`, Apple Silicon, Metal + CPU fallback |

### Install and upgrade

- **Windows:** run `Dicta-0.6.0-Setup.exe`. Settings, `replacements.txt` and downloaded models in `%LOCALAPPDATA%\Dicta` stay untouched.
- **Linux and macOS:** unpack the archive and run `./install.sh` (installs in `~/.local`; `--uninstall` keeps settings and models).

### Notes

- No administrator rights are needed.
- No model weights are bundled in the packages. Models are downloaded on demand with SHA-256 checks and keep their own licenses.
- Packages are not code-signed yet. Windows may show a SmartScreen warning, and `install.sh` clears the macOS download quarantine flag on its own copy.
- Application code is MIT licensed. See `NOTICE` and `THIRD_PARTY_NOTICES.md`.
