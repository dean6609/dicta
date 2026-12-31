# Models

Setup automatically recommends **Cohere Transcribe 2** (`Q8_0`) on systems with
a capable GPU (Vulkan on Windows, Metal on macOS) or **Cohere Transcribe 2 Nano**
(`Q8_0`) on CPU-only or low-VRAM systems, or lets the user open a model picker.
Vulkan VRAM-aware hardware filtering (applying `CPU_MAX_MODEL_BYTES` on CPU-only
and low-VRAM systems) filters oversized models out of setup and the picker. On
Windows, the tray exposes recommended models directly in its **Models** submenu
(`tray.rs`), with **More models…** opening `models_ui.rs`. Cancelling a download
preserves the previous selection. Models run locally and are kept separately
from program files. The bundled engine supports every catalog entry
(`min_engine` no newer than 0.6.0).

## Metadata

| File | Purpose |
| --- | --- |
| models/manifest.json | Default CPU and GPU models, download pins and attribution |
| models/recommended.json | Initial recommendations |
| models/catalog.json | ASR catalog adapted from Handy schema 2 (78 models) |

The catalog source commit is recorded in NOTICE and in the catalog's `source`
block. It is an ASR-only adaptation of Handy's schema 2 catalog: each entry
keeps its size, languages, quantization, source and license metadata plus
`min_engine` and `curated`. Update model metadata and the native engine
together when a model needs a newer engine. No model weights belong in Git or
installer payloads. When a catalog update changes a model's pinned files, the
new file is downloaded on demand and older cached files are left untouched.

## Download and recognition

native/models.rs handles catalog lookup, hardware filtering, cached models and
verified HTTPS downloads. native/platform/windows/tray.rs exposes recommended
models in the tray's **Models** submenu, and native/platform/windows/models_ui.rs
owns the full picker. Downloads run on a worker, validate their expected size
and hash, and publish atomically. Cancellation removes the partial file. Setup
prepares the model before replacing an existing installation.

Models with language detection receive no forced language hint. Other models use
a supported language derived from the display language, with a fallback.
Output is not automatically translated. When cleanup is enabled, models that
support transcript styles run in `CLEAN` mode (`VERBATIM` when disabled), and
terms from `replacements.txt` are passed into native vocabulary biasing on
models that support it before mechanical cleanup and whole-word replacements
run.

Recommendations:

- **Cohere Transcribe 2** (GPU default, Apache-2.0, 14 languages, ~2,243 MiB):
  high-accuracy 2.1B multilingual model with automatic language detection and
  native `CLEAN` / `VERBATIM` transcript style support. Recommended automatically
  when a hardware GPU is detected.
- **Cohere Transcribe 2 Nano** (CPU default, Apache-2.0, 14 languages, ~503 MiB):
  fast, lightweight 456M sibling with automatic language detection and native
  `CLEAN` / `VERBATIM` transcript style support. Recommended automatically on
  CPU-only systems.
- **Parakeet Ultra** (CC BY 4.0, 25 European languages, ~706 MiB): Moondream's
  post-training of NVIDIA Parakeet TDT 0.6B v3, converted by handy-computer.
  Strong general dictation in European languages, including background noise and
  long recordings. It tends to lock onto one language per recording and spells
  foreign terms phonetically.
- **Qwen3-ASR 0.6B**: for speech that mixes Spanish and English, Qwen3-ASR kept
  English terms and sentence structure across pauses in testing, at about twice
  Parakeet's CPU time. It also covers Chinese, Cantonese and other Asian
  languages.
- **Whisper large-v3-turbo**: broadest language coverage (100 languages), slower
  on CPU.

The full catalog also includes other supported models such as Parakeet TDT v3,
Nemotron Labs Unified, Voxtral, Canary and GigaAM.
The user word list in `replacements.txt` supports both `heard = written`
replacements and plain terms for native vocabulary biasing.
Available memory, languages and recognition quality depend on the selected
model; catalog inclusion does not guarantee every model works fast on every PC.

Downloaded weights retain their own licenses. Use each model's source details
for its terms, especially entries marked "other" or non-commercial licenses.
The application's MIT license does not relicense model weights.
