# Sourced by build.sh and test_host.sh.
PYTHON_VERSION=3.15.3
QUICKJS_TAG=v0.19.0
QUICKJS_COMMIT=1be9d97be830a174ac53ff64fa3d819d264c62df

# fetch <url> <file> <sha256>
fetch() {
  mkdir -p "$(dirname "$2")"
  [ -f "$2" ] || curl -fL --retry 5 -o "$2" "$1"
  echo "$3  $2" | sha256sum -c -
}

# quickjs_source <folder>
quickjs_source() {
  [ -d "$1" ] || git clone --depth 1 --branch "$QUICKJS_TAG" https://github.com/quickjs-ng/quickjs.git "$1"
  local commit
  commit="$(git -C "$1" rev-parse HEAD)"
  if [ "$commit" != "$QUICKJS_COMMIT" ]; then
    echo "QuickJS $QUICKJS_TAG is $commit, not $QUICKJS_COMMIT" >&2
    return 1
  fi
}
