<div align="center">

<img src="docs/images/hero.svg" alt="Dicta: local voice typing for Windows, Linux and macOS." width="100%">

<br>

[![Windows x64](https://img.shields.io/badge/Windows_x64-202226?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/dean6609/dicta/releases/latest)
[![Linux x64](https://img.shields.io/badge/Linux_x64-202226?style=for-the-badge&logo=linux&logoColor=white)](https://github.com/dean6609/dicta/releases/latest)
[![macOS arm64](https://img.shields.io/badge/macOS_arm64-202226?style=for-the-badge&logo=apple&logoColor=white)](https://github.com/dean6609/dicta/releases/latest)

[![Latest release](https://img.shields.io/github/v/release/dean6609/dicta?style=for-the-badge&color=31343A&label=release)](https://github.com/dean6609/dicta/releases/latest)
[![Build](https://img.shields.io/github/actions/workflow/status/dean6609/dicta/native.yml?branch=main&style=for-the-badge&label=build)](https://github.com/dean6609/dicta/actions/workflows/native.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-2A2E37?style=for-the-badge)](LICENSE)

**Local voice typing for Windows, Linux and macOS.**<br>
Built in Rust and C++ with 78 local GGUF speech models, no web runtime and no cloud account.<br>
Run **Dicta** in the system tray / menu bar on **Windows, macOS and Linux** (`Ctrl + Space` on Windows/Linux, `Option + Space` on macOS, or `dicta --toggle` on Wayland) to type straight into the focused app, or use `dicta --record` in any terminal to print text to `stdout`.

[How it works](#how-it-works) · [What you get](#what-you-get) · [Install](#install) · [Speech models](#speech-models) · [Pauses and word list](#pauses-punctuation-and-your-own-words) · [Privacy](#privacy-and-architecture) · [FAQ](#faq)

</div>

## How it works

<img src="docs/images/how-it-works.svg" alt="Step 1: press Ctrl + Space on Windows or Linux X11, Option + Space on macOS, bind dicta --toggle on Wayland, or run dicta --record in a terminal. Step 2: speak while audio is recognized locally. Step 3: text appears at your cursor in desktop mode or on stdout with --record." width="100%">

- **Desktop tray / menu bar app (Windows, macOS, Linux):** click where you want to write, press the shortcut (**Ctrl + Space** on Windows and Linux X11, **Option + Space** on macOS, or a system shortcut bound to `dicta --toggle` on Wayland) and speak, then press it again to insert the text. Press **Esc** to cancel. Microphone, models, shortcut and startup live in the tray / menu bar.
- **Terminal CLI (all platforms):** run `dicta --record`, speak and press **Enter**. Dicta prints the recognized text to `stdout` so you can pipe it into `wl-copy`, `xclip`, `pbcopy` or any script.

## What you get

<img src="docs/images/features-grid.svg" alt="Six core features of Dicta: local and private, native and light with no web runtime, safe text output, cleanup and word list, 78 downloadable GGUF models, and Windows, Linux and macOS packages." width="100%">

## Install

All three platforms are built from the same Rust and C++ core and published in the [latest release](https://github.com/dean6609/dicta/releases/latest) with no model weights bundled.

| Platform | Package (0.5.0) | Size | Experience and requirements |
| --- | --- | --- | --- |
| **Windows x64** | `Dicta-0.5.0-Setup.exe` | ~56 MiB | Tray app, `Ctrl + Space` shortcut and direct typing. Vulkan GPU or CPU. |
| **Linux x64** | `Dicta-0.5.0-Linux-x64.tar.gz` | ~9.5 MiB | Tray app (X11 `Ctrl + Space`, Wayland `dicta --toggle`) and terminal CLI (`dicta --record`). CPU (per-ISA modules), glibc 2.35+ and ALSA. |
| **macOS arm64** | `Dicta-0.5.0-macOS-arm64.tar.gz` | ~3.2 MiB | Menu bar app (`Option + Space`, floating indicator, direct paste with Accessibility) and terminal CLI (`dicta --record`). Apple Silicon, Metal with CPU fallback. |

### Windows x64 (tray app)

1. Download **Dicta-0.5.0-Setup.exe** from the [latest release](https://github.com/dean6609/dicta/releases/latest).
2. Run it and choose a speech model. Dicta filters models to what fits your hardware—recommending **Cohere Transcribe 2** on systems with a capable GPU or **Cohere Transcribe 2 Nano** on CPU-only / low-VRAM systems—and you can switch anytime from the tray's **Models** submenu.
3. Open any app and press **Ctrl + Space**.

Setup downloads the chosen model once (~2,243 MiB for Cohere Transcribe 2 on GPU, ~503 MiB for Cohere Transcribe 2 Nano on CPU) and checks its SHA-256 hash. No administrator rights are needed, and settings and models survive updates and uninstalls.

### Linux x64 and macOS arm64 (desktop app & CLI)

1. Download **Dicta-0.5.0-Linux-x64.tar.gz** or **Dicta-0.5.0-macOS-arm64.tar.gz** from the [latest release](https://github.com/dean6609/dicta/releases/latest).
2. Unpack it and run the per-user installer. It installs into `~/.local` and offers to download the recommended model:

   ```sh
   tar -xzf Dicta-*.tar.gz
   ./Dicta-*/install.sh
   ```

3. Launch the desktop app (or dictate from a terminal):

   ```sh
   dicta                             # tray / menu bar desktop app
   dicta --toggle                    # toggle dictation (bind on Wayland)
   dicta --record                    # print text to stdout
   dicta --record | wl-copy          # Wayland clipboard
   dicta --record | xclip -sel clip  # X11 clipboard
   dicta --record | pbcopy           # macOS clipboard
   ```

On **macOS**, grant Accessibility permission when prompted so Dicta can paste straight into the active app (otherwise Dicta keeps the transcript ready to copy). On **Linux Wayland**, bind a desktop shortcut to `dicta --toggle` (and optionally `dicta --cancel`).

`install.sh --uninstall` removes the program and keeps settings and models. Use `--prefix DIR` to install somewhere else. Other Linux or macOS architectures can [build from source](CONTRIBUTING.md#build-on-linux-or-macos).

> [!NOTE]
> Packages are not code-signed yet. On Windows, SmartScreen may show a warning; choose **More info -> Run anyway** or [build it yourself](CONTRIBUTING.md). On macOS, `install.sh` clears the download quarantine flag on its own copy.
>
> Upgrading from **Dictado Lite**? Dicta automatically migrates your `settings.json`, `replacements.txt` and cached `.gguf` models from the previous Dictado Lite folder without deleting your old files or re-downloading models. On Windows, Setup also cleans up the old manifest-owned program files and moves Start with Windows over to Dicta.

## Speech models

No model weights are bundled in any package. Models are downloaded on demand from a local catalog of **78 ASR models covering 104 languages** in GGUF format (`transcribe.cpp 0.6.0`), starting at 34 MiB. Each catalog entry uses its default quantization (`Q8_0` for the recommended models below).

<img src="docs/images/models-overview.svg" alt="Recommended speech models compared by Q8_0 download size, supported languages, parameter count and license: Cohere Transcribe 2 (GPU default), Cohere Transcribe 2 Nano (CPU default), Parakeet Ultra, Qwen3-ASR 0.6B and Whisper Large v3 Turbo." width="100%">

| Model | Default size | Params | Languages | License | Good fit for |
| --- | --- | --- | --- | --- | --- |
| **Cohere Transcribe 2** *(GPU default)* | `Q8_0` · 2,243 MiB | 2.1B | 14 | Apache-2.0 | Most accurate multilingual and mixed-language dictation on GPU systems |
| **Cohere Transcribe 2 Nano** *(CPU default)* | `Q8_0` · 503 MiB | 456M | 14 | Apache-2.0 | Fast, lightweight dictation with automatic language detection on CPU-only systems |
| **Parakeet Ultra** | `Q8_0` · 706 MiB | 627M | 25 | CC BY 4.0 | General dictation in European languages, including noise and longer clips |
| **Qwen3-ASR 0.6B** | `Q8_0` · 811 MiB | 782M | 30 | Apache-2.0 | Mixed Spanish and English terms plus Chinese, Cantonese and Asian languages (~2x Parakeet CPU time) |
| **Whisper Large v3 Turbo** | `Q8_0` · 845 MiB | 809M | 100 | MIT | Broadest language coverage (100 languages); best with a GPU |

Smaller models such as Moonshine (from 34 MiB) are available in the catalog (`dicta --download-model <catalog-key>` on CLI or the Models picker on Windows). See [docs/models.md](docs/models.md) for catalog details and per-model licensing.

## Pauses, punctuation and your own words

Speech models close a sentence whenever you pause. Cleanup (on by default; pass `--raw` on CLI) enables the model's native clean transcript style when supported (such as Cohere Transcribe 2), keeps one mark per pause, drops marks before the first word and rejoins a sentence split before a connecting word such as *y*, *porque*, *and* or *because*. Text that looks like code is left alone.

English names and technical terms inside Spanish speech are often spelled the way they sound. To fix recurring terms, create `replacements.txt` in your data folder (`%LOCALAPPDATA%\Dicta` on Windows, `~/Library/Application Support/Dicta` on macOS or `~/.local/share/dicta` on Linux) with one entry per line. When cleanup is enabled, `heard = written` entries are applied as whole-word, case-insensitive replacements, and both `written` targets and plain terms (lines without `=`) are passed into native vocabulary biasing on models that support it:

```text
# heard = written (or a plain term for vocabulary biasing)
hit have = GitHub
pul request = pull request
Kubernetes
```

If you mix Spanish and English often, try **Qwen3-ASR 0.6B**. In our tests it kept English terms (*deploy*, *staging*, *pull request*) and did not split sentences at pauses, at roughly twice the CPU time of Parakeet. **Cohere Transcribe 2** is another option for mixed speech if you have a capable GPU.

## Privacy and architecture

<img src="docs/images/architecture.svg" alt="Local data flow: microphone capture in RAM, local recognition with transcribe.cpp 0.6.0 and ggml, mechanical cleanup and safe output stay on your machine, separate from the one-time SHA-256 verified HTTPS model download." width="100%">

- **Audio stays in RAM:** microphone input is resampled to 16 kHz mono in memory and discarded after recognition. No audio or transcripts are saved.
- **No telemetry:** the network is only touched when you download a model, and each download is verified against its expected byte size and SHA-256 hash.
- **Careful output:** in desktop mode on Windows, macOS and Linux, Dicta checks that the target application did not change, waits for modifier keys to be released, restores the clipboard only while still owned by the app and keeps failed inserts so you can copy them manually. In CLI mode (`dicta --record`), Dicta prints plain text to `stdout` and never touches other windows.

See [docs/architecture.md](docs/architecture.md) for the module layout, threading and per-OS data folders.

## FAQ

<details>
<summary><strong>Does it send my voice or text to any server?</strong></summary>

No. Recognition runs locally with `transcribe.cpp` and `ggml`. The only network request is downloading a speech model when you ask for one.

</details>

<details>
<summary><strong>Do I need a GPU?</strong></summary>

No. All recommended models run on the CPU. A Vulkan GPU on Windows or Apple Silicon Metal on macOS speeds things up automatically, and any GPU failure falls back to the CPU.

</details>

<details>
<summary><strong>Why does Windows SmartScreen warn about the installer (or macOS quarantine the archive)?</strong></summary>

Packages are not code-signed yet. You can inspect the build workflow in `.github/workflows/native.yml` or build the same binaries locally with the steps in [CONTRIBUTING.md](CONTRIBUTING.md).

</details>

<details>
<summary><strong>How is Dicta related to Handy and Dictado Lite?</strong></summary>

Dicta is the new name for **Dictado Lite** starting with 0.5.0. It is an independent, reduced derivative of [Handy](https://github.com/cjpais/Handy) v0.9.8, rewritten as a native Rust and C++ app with no web runtime, and adapts Handy's MIT-licensed ASR model catalog. Handy installations, settings and model caches are completely separate.

</details>

## Build it yourself

Clone the repo and build everything on your own machine. No private services or accounts are required; the build only downloads the public crates and toolchains it needs.

- [CONTRIBUTING.md](CONTRIBUTING.md): build steps and checks for Windows, Linux and macOS
- [docs/architecture.md](docs/architecture.md): modules, threads and data flow
- [docs/models.md](docs/models.md): model metadata, recommendations and licenses
- [AGENTS.md](AGENTS.md): project intentions and guide for coding assistants

## License and credits

Application code is [MIT licensed](LICENSE) and derived from [Handy](https://github.com/cjpais/Handy), using the native `transcribe.cpp` / `ggml` engine. Original attribution is kept in [NOTICE](NOTICE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Speech models are downloaded separately and keep their own licenses. The recommended **Cohere Transcribe 2** (GPU default) and **Cohere Transcribe 2 Nano** (CPU default) models are released by Cohere Labs under Apache-2.0 and converted to GGUF by `handy-computer`. No model weights are included in any package.
