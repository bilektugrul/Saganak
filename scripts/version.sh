#!/usr/bin/env bash
# Prints the name a build gets: the version with SAGANAK_RELEASE set, otherwise the commit it is built from.
# `version.sh number` prints how many commits the build has behind it instead, or nothing where git can't tell.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "${1:-}" = number ]; then
    if [ "$(git rev-parse --is-shallow-repository 2>/dev/null || true)" = false ]; then
        git rev-list --count HEAD
    fi
    exit 0
fi
if [ -n "${SAGANAK_RELEASE:-}" ]; then
    sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1
else
    dirty=""
    [ -z "$(git status --porcelain --untracked-files=no)" ] || dirty="-dirty"
    echo "$(git rev-parse --short HEAD)$dirty"
fi
