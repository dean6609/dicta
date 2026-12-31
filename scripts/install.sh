#!/bin/sh
# Install Dicta for the current user, from the unpacked release folder.
#   ./install.sh [--prefix DIR]     install into DIR (default ~/.local)
#   ./install.sh --uninstall        remove the program; settings and models stay
# Program files go to DIR/lib/dicta and the command to DIR/bin.
set -eu
prefix="$HOME/.local"
action=install
while [ $# -gt 0 ]; do
    case $1 in
    --prefix)
        prefix=${2:?"--prefix needs a folder"}
        shift
        ;;
    --uninstall) action=uninstall ;;
    *)
        sed -n '2,5s/^# \{0,1\}//p' "$0"
        exit 2
        ;;
    esac
    shift
done
home="$prefix/lib/dicta"
link="$prefix/bin/dicta"
old_home="$prefix/lib/dictado-lite"
old_link="$prefix/bin/dictado-lite"
if [ "$(uname -s)" = Darwin ]; then
    data="$HOME/Library/Application Support/Dicta"
    old_data="$HOME/Library/Application Support/DictadoLite"
    desktop_file=""
    launch_agent="$HOME/Library/LaunchAgents/com.dicta.app.plist"
else
    data="${XDG_DATA_HOME:-$HOME/.local/share}/dicta"
    old_data="${XDG_DATA_HOME:-$HOME/.local/share}/dictado-lite"
    desktop_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    desktop_file="$desktop_dir/dicta.desktop"
    launch_agent=""
fi

# Only a link into our own folder is ours to replace or remove.
owned_link() {
    [ -L "$link" ] && [ "$(readlink "$link")" = "$home/dicta" ]
}

migrate_legacy_data() {
    [ -d "$old_data" ] && [ ! -L "$old_data" ] || return 0
    [ ! -L "$data" ] || return 0
    migrated=0
    for file in settings.json replacements.txt; do
        src="$old_data/$file"
        dst="$data/$file"
        if [ -f "$src" ] && [ ! -L "$src" ] && [ ! -e "$dst" ] && [ ! -L "$dst" ]; then
            mkdir -p "$data"
            tmp="$data/.$file.tmp.$$"
            rm -f "$tmp"
            if cp "$src" "$tmp"; then
                if ln "$tmp" "$dst" 2>/dev/null; then
                    migrated=1
                elif [ ! -e "$dst" ] && [ ! -L "$dst" ] && mv "$tmp" "$dst"; then
                    migrated=1
                fi
            fi
            rm -f "$tmp"
        fi
    done
    if [ -d "$old_data/models" ] && [ ! -L "$old_data/models" ] && [ ! -L "$data/models" ]; then
        for src in "$old_data/models"/*.gguf; do
            [ -f "$src" ] && [ ! -L "$src" ] || continue
            base=$(basename "$src")
            dst="$data/models/$base"
            if [ ! -e "$dst" ] && [ ! -L "$dst" ]; then
                mkdir -p "$data/models"
                if ln "$src" "$dst" 2>/dev/null; then
                    migrated=1
                else
                    tmp="$data/models/.$base.tmp.$$"
                    rm -f "$tmp"
                    if cp "$src" "$tmp"; then
                        if ln "$tmp" "$dst" 2>/dev/null; then
                            migrated=1
                        elif [ ! -e "$dst" ] && [ ! -L "$dst" ] && mv "$tmp" "$dst"; then
                            migrated=1
                        fi
                    fi
                    rm -f "$tmp"
                fi
            fi
        done
    fi
    if [ "$migrated" -eq 1 ]; then
        echo "Migrated settings and models from $old_data to $data (original kept)."
    fi
}

if [ $action = uninstall ]; then
    if [ -e "$home" ] || owned_link; then
        owned_link && rm "$link"
        rm -rf "$home"
        if [ -n "$desktop_file" ] && [ -f "$desktop_file" ] && [ ! -L "$desktop_file" ]; then
            rm -f "$desktop_file"
        fi
        if [ -n "$launch_agent" ] && [ -f "$launch_agent" ] && [ ! -L "$launch_agent" ]; then
            rm -f "$launch_agent"
        fi
        echo "Removed Dicta from $prefix."
    else
        if [ -n "$desktop_file" ] && [ -f "$desktop_file" ] && [ ! -L "$desktop_file" ]; then
            rm -f "$desktop_file"
        fi
        if [ -n "$launch_agent" ] && [ -f "$launch_agent" ] && [ ! -L "$launch_agent" ]; then
            rm -f "$launch_agent"
        fi
        echo "Dicta is not installed in $prefix."
    fi
    echo "Settings, word list and models were kept in: $data"
    exit 0
fi

source=$(cd "$(dirname "$0")" && pwd)
if [ ! -x "$source/dicta" ]; then
    echo "Run this script from the unpacked release folder." >&2
    exit 1
fi
if [ -e "$link" ] || [ -L "$link" ]; then
    if ! owned_link; then
        echo "$link already exists and is not from this installer; nothing was changed." >&2
        exit 1
    fi
fi

# Copy into a fresh folder first, so a failed copy never breaks a working install.
mkdir -p "$prefix/lib" "$prefix/bin"
rm -rf "$home.new"
mkdir "$home.new"
for item in dicta lib LICENSE NOTICE THIRD_PARTY_NOTICES.md licenses; do
    [ -e "$source/$item" ] && cp -R "$source/$item" "$home.new/"
done
rm -rf "$home"
mv "$home.new" "$home"
ln -sfn "$home/dicta" "$link"
if [ "$(uname -s)" = Darwin ]; then
    # The binary is not signed by a registered developer; clear the download
    # flag on this copy so macOS lets it run from the terminal.
    xattr -dr com.apple.quarantine "$home" 2>/dev/null || true
elif command -v ldd >/dev/null 2>&1 && ldd "$home/dicta" | grep -q "not found"; then
    echo "Missing system libraries:" >&2
    ldd "$home/dicta" | grep "not found" >&2
    echo "Install ALSA (libasound2 on Debian/Ubuntu, alsa-lib on Fedora/Arch) and run this again." >&2
    exit 1
fi
echo "Installed Dicta in $home"
if [ -n "$desktop_file" ] && [ ! -L "$desktop_dir" ] && [ ! -L "$desktop_file" ]; then
    mkdir -p "$desktop_dir"
    cat >"$desktop_file" <<EOF
[Desktop Entry]
Type=Application
Name=Dicta
Comment=Local voice typing
Exec=$link
Icon=audio-input-microphone
Terminal=false
Categories=Utility;Accessibility;
EOF
fi

migrate_legacy_data

if [ -L "$old_link" ] && [ "$(readlink "$old_link")" = "$old_home/dictado-lite" ]; then
    echo "Previous dictado-lite install was left untouched in $old_home."
fi

case ":$PATH:" in
*":$prefix/bin:"*) command=dicta ;;
*)
    command="$link"
    echo "Add $prefix/bin to your PATH to run it as just 'dicta'."
    ;;
esac

# Weights are downloaded separately, once, and verified before use.
if ! ls "$data/models" 2>/dev/null | grep -q '\.gguf$'; then
    answer=n
    if [ -t 0 ]; then
        if [ "$(uname -s)" = Darwin ]; then
            rec_size="about 2.2 GiB"
        else
            rec_size="about 503 MiB"
        fi
        printf "Download the recommended speech model now (%s)? [Y/n] " "$rec_size"
        read -r answer || answer=n
        answer=${answer:-y}
    fi
    case $answer in
    [Yy]*) "$link" --download-model >/dev/null && echo "Model saved in $data/models" ;;
    *) echo "Download it later with: $command --download-model" ;;
    esac
fi
echo "Launch the desktop app with: $command"
if [ "$(uname -s)" != Darwin ]; then
    echo "On Wayland, bind a desktop shortcut to: $command --toggle"
fi
echo "Or dictate in a terminal with: $command --record"
