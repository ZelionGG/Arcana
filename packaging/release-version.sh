#!/usr/bin/env bash
set -euo pipefail

version="$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml","rb"))["package"]["version"])')"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)\.[0-9]+)?$ ]]; then
  echo "Unsupported release version $version" >&2
  exit 1
fi
if [[ "$GITHUB_EVENT_NAME" == push && "$GITHUB_REF_NAME" != "v$version" ]]; then
  echo "Expected tag v$version, got $GITHUB_REF_NAME" >&2
  exit 1
fi
echo "version=$version"
# Arch forbids hyphens in pkgver and sorts 1.0.0rc1 before 1.0.0.
echo "arch_version=$(sed -E 's/-(alpha|beta|rc)\./\1/' <<< "$version")"
