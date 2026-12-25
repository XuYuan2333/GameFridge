#!/usr/bin/env bash
# 交叉编译内置锁帧引擎（x64 + x86）。工具链默认用仓库外的 llvm-mingw，可用 MINGW_DIR 覆盖。
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="$HERE/../Resources"
MINGW="${MINGW_DIR:-$HERE/../../../.tools/llvm-mingw-20261215-ucrt-ubuntu-22.04-x86_64/bin}"

mkdir -p "$OUT"
for arch in x86_64 i686; do
  if [ "$arch" = "x86_64" ]; then tag=x64; else tag=x86; fi
  out="$OUT/gtlimiter_${tag}.dll"
  "$MINGW/${arch}-w64-mingw32-gcc" -O2 -s -shared -Wall -Wextra -Wno-unused-parameter \
    -o "$out" "$HERE/gtlimiter.c" -ld3d11 -ldxgi -ld3d9 -lwinmm -luser32 -lgdi32
  echo "built $out ($(stat -c%s "$out") bytes)"
done
