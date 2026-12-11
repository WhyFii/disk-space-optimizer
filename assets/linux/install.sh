#!/bin/sh
# Installs Disk Space Optimizer for the current user (no sudo needed):
#   ~/.local/bin/disk-space-optimizer               the app
#   ~/.local/share/applications/...desktop          app menu entry
#   ~/.local/share/icons/hicolor/256x256/apps/...   icon
# Run it from the extracted folder:  ./install.sh
# Uninstall:                        ./install.sh --uninstall
set -e
cd "$(dirname "$0")"

bin="$HOME/.local/bin/disk-space-optimizer"
desktop="$HOME/.local/share/applications/disk-space-optimizer.desktop"
icon="$HOME/.local/share/icons/hicolor/256x256/apps/disk-space-optimizer.png"

if [ "$1" = "--uninstall" ]; then
    rm -f "$bin" "$desktop" "$icon"
    echo "Disk Space Optimizer removed."
    exit 0
fi

mkdir -p "$(dirname "$bin")" "$(dirname "$desktop")" "$(dirname "$icon")"
install -m 755 disk-space-optimizer "$bin"
install -m 644 icon.png "$icon"
# Absolute path, so the menu entry works even if ~/.local/bin isn't on PATH.
sed "s|^Exec=.*|Exec=$bin|" disk-space-optimizer.desktop > "$desktop"
chmod 644 "$desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$(dirname "$desktop")" || true

echo "Installed. Open \"Disk Space Optimizer\" from your app menu, or run: $bin"
