#!/usr/bin/env bash
# Tries the launcher, the packed standard library, run.py and QuickJS on this Linux computer, before any phone does.
# Needs Python 3.15 as python3 with its headers and shared library, a C compiler, cmake, curl and git.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=versions.sh
. "$HERE/versions.sh"
WORK="$HERE/work/host"
YTDLP_VERSION=2026.12.12
YTDLP_SHA256=64dc23fcd1838b1c085d20b4e60c63add7d8847f93348f58f28dc91ddf9a07cf

fail() {
  echo "FAILED: $1" >&2
  exit 1
}

rm -rf "$WORK"
mkdir -p "$WORK/modules"
BASE="$(python3 -c 'import sys; print(sys.base_prefix)')"
STDLIB="$(python3 -c 'import sysconfig; print(sysconfig.get_path("stdlib"))')"
# shellcheck disable=SC2046
cc -O2 -Wall "$HERE/launcher.c" -o "$WORK/launcher" \
  $("$BASE/bin/python3.15-config" --includes --ldflags --embed) -Wl,-rpath,"$BASE/lib"
python3 "$HERE/pack_stdlib.py" "$WORK/stdlib.zip" "$STDLIB"
for module in "$STDLIB"/lib-dynload/*.so; do
  name="$(basename "$module")"
  ln -s "$module" "$WORK/modules/${name%%.*}.so"
done
fetch "https://github.com/yt-dlp/yt-dlp/releases/download/$YTDLP_VERSION/yt-dlp" "$WORK/yt-dlp" "$YTDLP_SHA256"
run() { "$WORK/launcher" "$WORK/stdlib.zip" "$WORK/modules" "$@"; }

for turn in first second; do
  start="$(date +%s%N)"
  version="$(run "$HERE/run.py" "$WORK/yt-dlp" --ignore-config --version 2> "$WORK/errors")" || {
    cat "$WORK/errors" >&2
    fail "yt-dlp doesn't start"
  }
  took=$(( ($(date +%s%N) - start) / 1000000 ))
  echo "$turn run: $version in $took ms, $(cat "$WORK/errors")"
  [ "$version" = "$YTDLP_VERSION" ] || fail "the version reads $version"
  grep -q '^saganak-usage: python ' "$WORK/errors" || fail "no usage line"
  [ "$(wc -l < "$WORK/errors")" = 1 ] || fail "more than the usage line in the error output"
  [ "$turn" = second ] || first_took="$took"
done
[ -s "$WORK/yt-dlp.cpython-315.zip" ] || fail "no compiled copy"
[ "$took" -lt "$first_took" ] || fail "the compiled copy isn't faster"

cat > "$WORK/pipe.py" <<'PY'
import os
r, w = os.pipe()
os.close(r)
try:
    os.write(w, b"x")
except BrokenPipeError:
    print("caught")
PY
[ "$(run "$WORK/pipe.py")" = caught ] || fail "a closed pipe ends Python"

cat > "$WORK/text.py" <<'PY'
import sys
print("ğüşİ", sys.stdout.encoding.lower())
PY
[ "$(run "$WORK/text.py")" = "ğüşİ utf-8" ] || fail "output isn't UTF-8"
[ "$(LC_ALL=C run "$WORK/text.py")" = "ğüşİ utf-8" ] || fail "output isn't UTF-8 with LC_ALL=C"

cat > "$WORK/certificates.py" <<'PY'
import ssl
print(ssl.create_default_context().cert_store_stats()["x509_ca"] > 0)
PY
[ "$(SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt run "$WORK/certificates.py")" = True ] \
  || fail "SSL_CERT_FILE isn't read"

quickjs_source "$HERE/work/quickjs"
cmake -S "$HERE/work/quickjs" -B "$WORK/quickjs" -DCMAKE_BUILD_TYPE=Release
cmake --build "$WORK/quickjs" --target qjs_exe -j "$(nproc)"
QJS="$WORK/quickjs/qjs"
"$QJS" --help > "$WORK/help" || true
grep -q '^QuickJS-ng version' "$WORK/help" || fail "QuickJS doesn't tell its version the way yt-dlp reads it"
echo 'console.log(JSON.stringify([1, 2].map(x => x * 2)))' > "$WORK/small.js"
[ "$("$QJS" --script "$WORK/small.js" 2> "$WORK/errors")" = "[2,4]" ] || fail "QuickJS gives the wrong answer"
[ ! -s "$WORK/errors" ] || fail "QuickJS writes to the error output"
echo "All good"
