# Native architecture

Dicta is a Rust core with a native C++ recognition engine and no web
runtime. On Windows, macOS and Linux it runs as a native desktop tray / menu bar
application, and the same binary provides terminal commands (`--record`,
downloads, IPC control). Model weights are downloaded separately.

| Location | Responsibility |
| --- | --- |
| native/main.rs | Entry point, terminal commands (`--record`, file recognition, downloads) |
| native/session.rs | Active-session state and rejection of cancelled results |
| native/engine/ | Native model ownership, recognition worker and cancellation |
| native/audio/ | Microphone capture and conversion to mono 16 kHz audio |
| native/cleanup.rs | Mechanical text cleanup and the user's word list |
| native/paths.rs | Per-user settings and model cache folder on each system |
| native/transfer.rs | One HTTPS download (WinHTTP on Windows, curl elsewhere) |
| native/platform/windows/ | Windows tray, shortcut, Direct2D indicator, settings and text insertion |
| native/platform/macos/ | macOS Objective-C bridge, menu bar, Carbon shortcut, floating panel, IPC and safe paste |
| native/platform/linux/ | Linux X11/Wayland daemon, StatusNotifier tray, IPC and safe text insertion |
| native/models.rs | Catalog, selected model and verified downloads |
| native/setup/ | Windows setup wizard, owned-file installation and removal |
| scripts/ | Build tools, checks, Windows installer and Linux/macOS packages |
| models/ | Catalog snapshot, recommendation list and default model metadata |
| licenses/ | Original dependency license texts required for distribution |

## Application flow

The first shortcut press starts recording (`Ctrl + Space` on Windows and Linux
X11, `Option + Space` on macOS, or `dicta --toggle` on Wayland); the second
stops capture and submits recognition. Escape cancels. Each platform's UI thread
owns native resources. Audio capture and inference work outside it; blocking
downloads run on a worker. Session IDs prevent late or cancelled results from
being inserted.

Audio stays in memory. Recognition produces text for the originally focused
editor. Insertion requires an unchanged destination and released modifiers.
Clipboard contents are restored only while still owned by the app; a newer user
copy is preserved. Failed insertion (or missing Accessibility permission on
macOS) retains text for explicit recovery.

The floating indicator on Windows and macOS does not take focus, and its
microphone bars use actual input levels. On Windows the tray controls
microphone, models (submenu), shortcut and startup with cleanup always on, while
Linux and macOS also expose a cleanup toggle. The model unloads after idle time,
and hidden UI runs no animation timer.

`dicta --record` is the same capture, recognition and cleanup without a window:
it records until Enter or a time limit and prints the text on any platform.

## Text cleanup

Cleanup combines native `CLEAN` transcript style (on supported models, with
`TIMESTAMPS_NONE`) with mechanical rules that never translate or guess words.
It removes repeated sentence marks left by pauses, rejoins a sentence the
recognizer split before a connecting word, drops unambiguous fillers (including
bare clause-start fillers) and repeated or accented stutters, and applies the
user's `replacements.txt` (both `heard = written` whole-word, case-insensitive
pairs and plain vocabulary lines forwarded to native vocabulary biasing). Text
that looks like code is left untouched. The word list is applied only when
cleanup is enabled.

## Installation and settings

Setup downloads or reuses the selected model before replacing an installation.
New installers contain no weights. Partial downloads never become active models.
Upgrade and uninstall operate on manifest-owned files and preserve unrelated files.

Program files live in %LOCALAPPDATA%/Programs/Dicta on Windows and in
~/.local/lib/dicta (command linked from ~/.local/bin) when the Linux or
macOS package is installed with install.sh. Settings, the word
list and models live in the per-user data folder and survive uninstall:
%LOCALAPPDATA%/Dicta on Windows, ~/Library/Application Support/Dicta
on macOS and $XDG_DATA_HOME/dicta (default ~/.local/share/dicta)
on Linux. When migrating from an earlier Dictado Lite install, Dicta copies
missing settings and replacements and links or copies cached GGUF models from
the legacy folder without deleting legacy user files or overwriting existing
Dicta files. On Windows, Setup also removes manifest-owned files from
%LOCALAPPDATA%/Programs/DictadoLite and hands over the Start with Windows entry
so both apps do not run side by side. Handy installations and caches remain
separate. See [model metadata](models.md) and [release steps](releasing.md).

## Engine builds

Windows links a prebuilt shared engine with loadable backends (CPU tiers and
Vulkan) produced by scripts/build-native.ps1. Linux and macOS compile the engine
statically from the crate sources through CMake during `cargo build`: CPU on
Linux, Metal with CPU fallback on macOS. The GPU request is Metal on macOS and
Vulkan elsewhere; any GPU failure retries once on the CPU. Release packages
never tune the engine for the build machine: scripts/package-unix.sh builds
Linux with shared libraries and per-tier CPU modules found through an
`$ORIGIN/lib` rpath, and macOS as the same static Metal binary.
