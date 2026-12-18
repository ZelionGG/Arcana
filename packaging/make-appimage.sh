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
  https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
curl -fsSL -o linuxdeploy-plugin-gstreamer.sh \
  https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gstreamer/432af639725bc8b99df12351e86bb2e8a6b3585f/linuxdeploy-plugin-gstreamer.sh
sha256sum --check <<EOF
c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d  linuxdeploy-x86_64.AppImage
d1cf90701047aa9583c274bb66dd82db352255374fbfb8f3c4c89a05fe23bce0  linuxdeploy-plugin-gstreamer.sh
EOF
chmod +x linuxdeploy-x86_64.AppImage linuxdeploy-plugin-gstreamer.sh

# Arcana is already stripped. The bundled strip cannot read modern RELR sections.
export NO_STRIP=1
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
bash "$root/packaging/smoke-test.sh" "$root/dist/arcana-${version}-x86_64.AppImage"
