#!/usr/bin/env bash
# 交叉编译注入到游戏进程的原生 DLL（x64 + x86）：
#   - gtlimiter  内置锁帧引擎（Present 钩子）
#   - gtpadblock 手柄独占（MinHook 钩 XInput，面板打开时屏蔽游戏收到的手柄输入）
# 工具链默认用仓库外的 llvm-mingw，可用 MINGW_DIR 覆盖。
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="$HERE/../resources"
MINGW="${MINGW_DIR:-$HERE/../../../.tools/llvm-mingw-20261215-ucrt-ubuntu-22.04-x86_64/bin}"

mkdir -p "$OUT"

for arch in x86_64 i686; do
  if [ "$arch" = "x86_64" ]; then tag=x64; else tag=x86; fi
  out="$OUT/gtlimiter_${tag}.dll"
  "$MINGW/${arch}-w64-mingw32-gcc" -O2 -s -shared -Wall -Wextra -Wno-unused-parameter \
    -o "$out" "$HERE/gtlimiter.c" -ld3d11 -ldxgi -ld3d9 -lwinmm -luser32 -lgdi32
  echo "built $out ($(stat -c%s "$out") bytes)"
done

# MinHook（BSD-2-Clause，源码在 native/minhook/）静态编进 gtpadblock DLL
for arch in x86_64 i686; do
  if [ "$arch" = "x86_64" ]; then tag=x64; else tag=x86; fi
  out="$OUT/gtpadblock_${tag}.dll"
  "$MINGW/${arch}-w64-mingw32-gcc" -O2 -s -shared -Wall -Wextra -Wno-unused-parameter \
    -I"$HERE/minhook/include" -I"$HERE/minhook/src" \
    -o "$out" "$HERE/gtpadblock.c" \
    "$HERE/minhook/src/buffer.c" "$HERE/minhook/src/hook.c" "$HERE/minhook/src/trampoline.c" \
    "$HERE/minhook/src/hde/hde32.c" "$HERE/minhook/src/hde/hde64.c" \
    -lkernel32 -luser32
  echo "built $out ($(stat -c%s "$out") bytes)"
done