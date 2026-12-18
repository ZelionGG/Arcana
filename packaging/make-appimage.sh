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

curl -fsSL -o linuxdeploy-x86_64.AppImage \
  https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage
curl -fsSL -o linuxdeploy-plugin-gstreamer.sh \
  https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gstreamer/master/linuxdeploy-plugin-gstreamer.sh
chmod +x linuxdeploy-x86_64.AppImage linuxdeploy-plugin-gstreamer.sh

export APPIMAGE_EXTRACT_AND_RUN=1
export PATH="$workdir:$PATH"
export LDAI_OUTPUT="$workdir/arcana-${version}-x86_64.AppImage"
export LINUXDEPLOY="$workdir/linuxdeploy-x86_64.AppImage"

./linuxdeploy-x86_64.AppImage \
  --appdir "$workdir/AppDir" \
  --executable "$bin" \
  --desktop-file "$root/packaging/arcana.desktop" \
  --icon-file "$root/assets/arcana.png" \
  --plugin gstreamer \
  --output appimage

mkdir -p "$root/dist"
mv "$LDAI_OUTPUT" "$root/dist/"
