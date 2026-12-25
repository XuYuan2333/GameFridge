#!/usr/bin/env bash
# 交叉编译 Windows x64 单 exe（Linux 云主机 + llvm-mingw）
# 用法：./build-win.sh        生成 target/x86_64-pc-windows-gnu/release/GameToolbox.exe
set -euo pipefail
cd "$(dirname "$0")"

TC="${LLVM_MINGW:-../../.tools/llvm-mingw-20261215-ucrt-ubuntu-22.04-x86_64}"
if [ ! -d "$TC" ]; then
  TC="$(ls -d ../../.tools/llvm-mingw-* 2>/dev/null | head -1)"
fi
[ -d "$TC" ] || { echo "找不到 llvm-mingw 工具链，请设置 LLVM_MINGW 环境变量"; exit 1; }
TC="$(cd "$TC" && pwd)"
export PATH="$HOME/.cargo/bin:$TC/bin:$PATH"

# rustc 的 windows-gnu 目标会链接 -lgcc / -lgcc_eh / libpthread.a / -lmsvcrt；
# llvm-mingw 用 libunwind + compiler-rt（clang_rt.builtins）替代了 libgcc，这里做一个映射目录。
SHIM="$(pwd)/.mingw-shim"
mkdir -p "$SHIM"
ln -sf "$TC/x86_64-w64-mingw32/lib/libunwind.a" "$SHIM/libgcc_eh.a"
ln -sf "$(ls "$TC"/lib/clang/*/lib/windows/libclang_rt.builtins-x86_64.a | head -1)" "$SHIM/libgcc.a"

export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="$TC/bin/x86_64-w64-mingw32-gcc"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_AR="$TC/bin/x86_64-w64-mingw32-ar"
export RUSTFLAGS="-L native=$SHIM -C link-arg=-Wl,--gc-sections"

cargo build --release --target x86_64-pc-windows-gnu -j "${JOBS:-2}" "$@"
ls -la target/x86_64-pc-windows-gnu/release/GameToolbox.exe