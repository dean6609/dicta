## Dictado Lite 0.4.0

Updated recognition engine and speech models.

### What's new

- **New engine (transcribe.cpp 0.6.0):** adds support for newer model families
  while keeping the same native app, shortcut, cleanup and text insertion.
- **Parakeet Ultra is the new recommended model:** Moondream's post-training of
  Parakeet TDT 0.6B v3 keeps the same 25 European languages and ~706 MiB size,
  with lower error rates in upstream benchmarks, including background noise
  and long recordings. Previously downloaded Parakeet TDT v3, Qwen3-ASR and
  Whisper medium models keep working. A few updated entries in the full catalog
  (including Whisper large-v3-turbo and several Canary and Moonshine
  conversions) must be downloaded again; old cached files are left untouched.
- **Updated model catalog:** 78 speech models, adding Cohere Transcribe 2 and
  Cohere Transcribe 2 Nano (14 languages, automatic language detection,
  verbatim and clean model styles; the app uses verbatim and its own cleanup),
  Nemotron Labs Unified ASR, GigaAM Multilingual v2 and Granite Speech 5.0.
  Recommended alternatives are Cohere Transcribe 2 Nano, Qwen3-ASR 0.6B and
  Whisper large-v3-turbo; Nemotron Streaming 3.5 is no longer recommended.
- **Notices:** added the Silero VAD license and updated the recommended model
  attribution (Moondream Parakeet Ultra, CC BY 4.0).

### Download

- **Windows x64:** download **Dictado-Lite-0.4.0-Setup.exe**, run it and
  choose your model. Existing installations can be updated with the same
  setup. Vulkan acceleration is used when available, with CPU fallback.
- **Linux x64:** download **Dictado-Lite-0.4.0-Linux-x64.tar.gz**, unpack it
  and run `./install.sh`. Needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12,
  Fedora 36 and later) and ALSA; recognition runs on the CPU.
- **macOS on Apple Silicon:** download
  **Dictado-Lite-0.4.0-macOS-arm64.tar.gz**, unpack it and run
  `./install.sh`. Recognition uses Metal.

No administrator rights are required. Settings and downloaded models survive
uninstall. No package is code-signed yet: Windows may show a SmartScreen
warning, and the macOS installer clears the download quarantine flag on its
own copy. Application code is MIT; downloaded models have their own licenses.
