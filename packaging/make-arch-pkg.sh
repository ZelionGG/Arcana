#!/usr/bin/env bash
set -euo pipefail

# Run as root inside archlinux:base-devel with the repo mounted at /src.
root="${SRC:-/src}"
version="${PKGVER:?PKGVER is required}"
cd "$root"

pacman -Syu --noconfirm --needed \
  rust clang pkgconf git \
  xdg-desktop-portal gstreamer gst-plugins-base gst-plugins-good gst-libav \
  libxkbcommon libxcb wayland fontconfig

export CARGO_TERM_COLOR="${CARGO_TERM_COLOR:-always}"
export CARGO_HOME="${CARGO_HOME:-/tmp/cargo}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/arcana-target}"
cargo build --release --locked
strip --strip-unneeded "$CARGO_TARGET_DIR/release/arcana"

stage="$(mktemp -d)"
install -Dm755 "$CARGO_TARGET_DIR/release/arcana" "$stage/arcana"
install -Dm644 packaging/arcana.desktop "$stage/arcana.desktop"
install -Dm644 assets/arcana.svg "$stage/arcana.svg"
install -Dm644 assets/arcana.png "$stage/arcana.png"
install -Dm644 LICENSE "$stage/LICENSE"
sed "s/^pkgver=.*/pkgver=${version}/" packaging/arch/PKGBUILD >"$stage/PKGBUILD"

id builder >/dev/null 2>&1 || useradd -m -U builder
mkdir -p "$root/dist"
chown -R builder:builder "$stage" "$root/dist"
su - builder -c "cd '$stage' && PKGDEST='$root/dist' makepkg -f"

tar -C "$stage" -czf "$root/dist/arcana-${version}-x86_64.tar.gz" \
  arcana arcana.desktop arcana.svg arcana.png LICENSE
