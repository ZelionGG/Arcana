#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="${1:?usage: make-appimage.sh VERSION}"
bin="$root/target/release/arcana"
[[ -x "$bin" ]] || {
  echo "missing $bin" >&2
  exit 1
}

workdir="$(mktemp -d)"
trap 'rm -rf "$workdir"' EXIT
cd "$workdir"

curl -sL -o linuxdeploy-x86_64.AppImage \
  https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage
curl -sL -o linuxdeploy-plugin-gtk.sh \
  https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/master/linuxdeploy-plugin-gtk.sh
curl -sL -o linuxdeploy-plugin-gstreamer.sh \
  https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gstreamer/master/linuxdeploy-plugin-gstreamer.sh
chmod +x linuxdeploy-x86_64.AppImage linuxdeploy-plugin-gtk.sh linuxdeploy-plugin-gstreamer.sh

export APPIMAGE_EXTRACT_AND_RUN=1
export PATH="$workdir:$PATH"
export OUTPUT="arcana-${version}-x86_64.AppImage"
export LINUXDEPLOY="$workdir/linuxdeploy-x86_64.AppImage"

./linuxdeploy-x86_64.AppImage \
  --appdir AppDir \
  --executable "$bin" \
  --desktop-file "$root/packaging/arcana.desktop" \
  --icon-file "$root/assets/arcana.png" \
  --plugin gtk \
  --plugin gstreamer \
  --output appimage

mkdir -p "$root/dist"
mv "$OUTPUT" "$root/dist/"
