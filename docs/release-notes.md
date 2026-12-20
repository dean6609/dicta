## Dicta 0.5.0

Dictado Lite is now **Dicta**, with packages for Windows, Linux and macOS and automatic data migration from earlier installs.

### What changed

- **New name and repository:** renamed the project, binaries (`dicta`, `dicta-setup`) and repository to `dean6609/dicta`. Earlier releases (`dictado-v0.1.0` through `dictado-v0.4.0`) remain unchanged as history.
- **Automatic data migration:** on first run or install, Dicta copies missing `settings.json` and `replacements.txt` files and links or copies cached `.gguf` models from the previous Dictado Lite data folder (`%LOCALAPPDATA%\DictadoLite`, `~/Library/Application Support/DictadoLite` or `~/.local/share/dictado-lite`) without deleting legacy files or re-downloading models.
- **Clean Windows handover:** `Dicta-0.5.0-Setup.exe` closes any running Dictado Lite instance, installs Dicta into `%LOCALAPPDATA%\Programs\Dicta`, removes manifest-owned files from the old `%LOCALAPPDATA%\Programs\DictadoLite` folder and moves an enabled Start with Windows entry to Dicta so both apps never run side by side.
- **Linux and macOS coexistence:** `install.sh` installs into `~/.local/lib/dicta` and `~/.local/bin/dicta`, migrates settings and models from the old folder and leaves any existing `dictado-lite` install untouched.
- **Engine and models:** keeps `transcribe.cpp 0.6.0` and the 78-model GGUF catalog with **Parakeet Ultra Q8_0** as the default model.

### Downloads

| Platform | File | Size | Notes |
| --- | --- | --- | --- |
| **Windows x64** (tray app) | `Dicta-0.5.0-Setup.exe` | `~57 MiB` | Per-user installer, `Ctrl + Space` dictation, Vulkan or CPU |
| **Linux x64** (CLI) | `Dicta-0.5.0-Linux-x64.tar.gz` | `~9.5 MiB` | Unpack and run `./install.sh`, `dicta --record`, glibc 2.35+ and ALSA, CPU |
| **macOS arm64** (CLI) | `Dicta-0.5.0-macOS-arm64.tar.gz` | `~3.2 MiB` | Unpack and run `./install.sh`, `dicta --record`, Apple Silicon, Metal + CPU fallback |

### Install and upgrade

- **Windows:** run `Dicta-0.5.0-Setup.exe`. Settings, `replacements.txt` and downloaded models migrate automatically to `%LOCALAPPDATA%\Dicta` and survive updates and uninstalls.
- **Linux and macOS:** unpack the archive and run `./install.sh` (installs in `~/.local`; `--uninstall` keeps settings and models).

### Notes

- No administrator rights are needed.
- No model weights are bundled in any package. Models are downloaded on demand with SHA-256 checks and keep their own licenses.
- Packages are not code-signed yet. Windows may show a SmartScreen warning, and `install.sh` clears the macOS download quarantine flag on its own copy.
- Application code is MIT licensed. See `NOTICE` and `THIRD_PARTY_NOTICES.md`.
