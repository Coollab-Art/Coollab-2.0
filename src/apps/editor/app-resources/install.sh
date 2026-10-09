#!/bin/sh
# Adds Coollab to your applications menu, for the current user only.
# Run it from the extracted folder: ./install.sh
# Undo with: ./install.sh --uninstall
set -eu

APP_ID=com.coollab_art.Coollab
HERE=$(cd "$(dirname "$0")" && pwd)
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$DATA/applications/$APP_ID.desktop" "$DATA/metainfo/$APP_ID.metainfo.xml"
    find "$DATA/icons/hicolor" -name "$APP_ID.png" -delete 2>/dev/null || true
    echo "Coollab removed from the applications menu. You can delete $HERE."
    exit 0
fi

mkdir -p "$DATA/applications" "$DATA/metainfo"
cp -r "$HERE/share/icons" "$DATA/"
cp "$HERE/share/metainfo/$APP_ID.metainfo.xml" "$DATA/metainfo/"
# The menu entry has to point at this folder, wherever it was extracted.
sed "s|^Exec=.*|Exec=\"$HERE/bin/Coollab\"|" "$HERE/share/applications/$APP_ID.desktop" \
    > "$DATA/applications/$APP_ID.desktop"
update-desktop-database "$DATA/applications" 2>/dev/null || true
gtk-update-icon-cache -q -t "$DATA/icons/hicolor" 2>/dev/null || true
echo "Coollab added to the applications menu. Keep this folder where it is: the menu entry points into it."
