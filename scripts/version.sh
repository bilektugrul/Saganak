#!/usr/bin/env bash
# Prints the name a build gets: the version with SAGANAK_RELEASE set, otherwise the commit it is built from.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -n "${SAGANAK_RELEASE:-}" ]; then
    sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1
else
    dirty=""
    [ -z "$(git status --porcelain --untracked-files=no)" ] || dirty="-dirty"
    echo "$(git rev-parse --short HEAD)$dirty"
fi
