# Models

Setup offers the recommended **Parakeet Ultra Q8_0** download or a model picker.
The picker shows recommendations first and can expand to the full downloadable
catalog. The tray can reopen it later. Cancelling a download preserves the
previous selection. Models run locally and are kept separately from program files.
The bundled engine supports every catalog entry (`min_engine` no newer than
0.6.0).

## Metadata

| File | Purpose |
| --- | --- |
| models/manifest.json | Default model, download pin and attribution |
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

native/models.rs handles catalog lookup, cached models and verified HTTPS
downloads. native/platform/windows/models_ui.rs owns the picker. Downloads run
on a worker, validate their expected size and hash, and publish atomically.
Cancellation removes the partial file. Setup prepares the model before replacing
an existing installation.

Models with language detection receive no forced language hint. Other models use
a supported language derived from the display language, with a fallback.
Output is not automatically translated.

Recommendations:

- **Parakeet Ultra** (default): Moondream's post-training of NVIDIA Parakeet TDT
  0.6B v3, CC BY 4.0, converted by handy-computer. Similar size (~706 MiB) and
  the same 25 European languages as v3, with lower error rates in upstream
  benchmarks, including background noise and long recordings. It tends to lock
  onto one language per recording and spells foreign terms phonetically.
- **Cohere Transcribe 2 Nano** (Apache-2.0, 14 languages): fastest of the
  recommended models, with automatic language detection. The model supports
  verbatim and clean transcript styles; the app uses its default verbatim
  output and applies its own optional cleanup. Its 2B sibling
  (`cohere-transcribe-2.0-gguf`) handles mixed-language speech better but needs
  a capable GPU.
- **Qwen3-ASR 0.6B**: for speech that mixes Spanish and English, Qwen3-ASR kept
  English terms and sentence structure across pauses in testing, at about twice
  Parakeet's CPU time. It also covers Chinese, Cantonese and other Asian
  languages.
- **Whisper large-v3-turbo**: broadest language coverage (100 languages), slower
  on CPU.

The full catalog also includes other supported models such as Parakeet TDT v3,
Cohere Transcribe 2 (2B), Nemotron Labs Unified, Voxtral, Canary and GigaAM.
The user word list in `replacements.txt` fixes recurring terms with any model.
Available memory, languages and recognition quality depend on the selected
model; catalog inclusion does not guarantee every model works fast on every PC.

Downloaded weights retain their own licenses. Use each model's source details
for its terms, especially entries marked "other" or non-commercial licenses.
The application's MIT license does not relicense model weights.
