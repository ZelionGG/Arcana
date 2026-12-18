#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
version="${1:?usage: make-tarball.sh VERSION}"
archive="dist/arcana-${version}-x86_64.tar.gz"
mkdir -p dist
tar -czf "$archive" LICENSE -C assets arcana.svg arcana.png \
  -C ../packaging arcana.desktop -C ../target/release arcana

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
tar -xzf "$archive" -C "$stage" LICENSE arcana.svg arcana.png arcana.desktop arcana
bash packaging/smoke-test.sh "$stage/arcana"
