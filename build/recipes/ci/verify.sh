#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../../.."
targets=vendor/proprietary
mkdir "$targets"
trap 'rm -rf -- "${targets:?}"' EXIT
work="$targets/packages"
mkdir "$work"

fetch_package() {
  local file="${1}_1.0.2-lnd25.1_loong64.deb"
  curl --proto '=https' --fail --silent --show-error --location --retry 3 --max-time 120 \
    "https://repo.aosc.io/aosc-repacks/loonggpu/$file" -o "$work/$file"
  printf '%s  %s\n' "$2" "$work/$file" | sha256sum --check
  dpkg-deb --extract "$work/$file" "$work/$1"
}

fetch_package libloong-gpucomp e3d4cd14f0ee5a8c347c5a1e8fa132cab44c4bee2fc5685d50c36c86ad9edb72
fetch_package loonggl 1d96d3428f965f4128b2cf8c75becc2af03a8d19dd77447a744a8ed518b1c9bd
fetch_package libldrm bc1ba9cd584a339a755926628ca42080ca508b7aa571a1ef885074d4fdb90bde

lib=usr/lib/loongarch64-linux-gnu
gl="$work/loonggl/$lib/gsgpu"
install -m 0644 -t "$targets" \
  "$work/libloong-gpucomp/$lib/libloong-gpucomp.so.1" \
  "$work/libldrm/$lib/libldrm.so.1.0.0" \
  "$gl/dri/gsgpu_dri.so" "$gl/gsgpu_gbm.so" "$gl/libEGL_gsgpu.so.0.0.0" \
  "$gl/libGLX_gsgpu.so.0.0.0" "$gl/libgsgpu_glapi.so.0.0.0"
rm -rf -- "${work:?}"

bash docs/verify.sh | awk '
  { print }
  $1 == "SKIP" && $2 ~ /^(G2-dev-toolchain|G5-decompiled-corpus)$/ { next }
  $1 ~ /^(FAIL|WARN|BLOCKED|SKIP)$/ { bad = 1 }
  END { exit bad }
'
