#!/usr/bin/env bash
# Build RS-player.
#
#   ./scripts/build.sh              # release build (default)
#   ./scripts/build.sh debug        # fast, unoptimised
#   ./scripts/build.sh release --offline
#
# Output: target/<profile>/RS-player
set -euo pipefail

cd "$(dirname "$0")/.."

PROFILE="${1:-release}"
shift || true

case "$PROFILE" in
    release) FLAGS=(--release) ;;
    debug)   FLAGS=() ;;
    *)       echo "用法: $0 [release|debug] [额外的 cargo 参数]" >&2; exit 2 ;;
esac

if ! command -v cargo >/dev/null 2>&1; then
    echo "未找到 cargo。请先安装 Rust 工具链：" >&2
    echo "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2
    exit 1
fi

# Optional unpacked build dependencies (g++, libstdc++ headers, and the
# fontconfig/freetype/xkbcommon/vulkan development files) under
# ~/.local/opt/rs-build-deps, for machines without them installed system-wide.
RS_DEPS="${RS_DEPS:-$HOME/.local/opt/rs-build-deps/usr}"
SYS_GCC_DIR=$(dirname "$(gcc -print-file-name=include 2>/dev/null || echo /usr/lib/gcc/x86_64-redhat-linux/16/include)")
if [ -d "$RS_DEPS" ]; then
    export PKG_CONFIG_PATH="$RS_DEPS/lib64/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
    export CPATH="$RS_DEPS/include${CPATH:+:$CPATH}"
    export LIBRARY_PATH="$SYS_GCC_DIR:$RS_DEPS/lib64${LIBRARY_PATH:+:$LIBRARY_PATH}"
    CXX_VER=$(ls "$RS_DEPS/include/c++" 2>/dev/null | head -n1 || true)
    export CPLUS_INCLUDE_PATH="$RS_DEPS/include/c++/$CXX_VER:$RS_DEPS/include/c++/$CXX_VER/x86_64-redhat-linux${CPLUS_INCLUDE_PATH:+:$CPLUS_INCLUDE_PATH}"
    if ! command -v c++ >/dev/null 2>&1 && [ -x "$RS_DEPS/bin/g++" ]; then
        export CXX="$RS_DEPS/bin/g++"
        GCC_VER=$(basename "$SYS_GCC_DIR")
        export COMPILER_PATH="$RS_DEPS/libexec/gcc/x86_64-redhat-linux/$GCC_VER:$SYS_GCC_DIR"
    fi
fi

# Prefer an unpacked local FFmpeg (see README "本机构建") when the system
# has no libavcodec.pc (Fedora's ffmpeg-free provides no development files).
RS_FFMPEG="${RS_FFMPEG:-$HOME/.local/opt/rs-ffmpeg/usr}"
if ! pkg-config --exists libavcodec 2>/dev/null; then
    if [ -d "$RS_FFMPEG/lib64/pkgconfig" ] && [ -f "$RS_FFMPEG/lib64/pkgconfig/libavcodec.pc" ]; then
        export RS_FFMPEG
        export PKG_CONFIG_PATH="$RS_FFMPEG/lib64/pkgconfig:$RS_FFMPEG/share/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
        export LD_LIBRARY_PATH="$RS_FFMPEG/lib64${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
        export LIBCLANG_PATH="$RS_FFMPEG/lib64"
        export CPATH="$RS_FFMPEG/include${CPATH:+:$CPATH}"
        CLANG_INC=$(echo "$RS_FFMPEG"/lib/clang/*/include)
        Gcc_INC=$(gcc -print-file-name=include 2>/dev/null || true)
        export BINDGEN_EXTRA_CLANG_ARGS="${CLANG_INC:+-isystem $CLANG_INC}${Gcc_INC:+ -isystem $Gcc_INC} -isystem /usr/include"
        echo "==> 使用本地 FFmpeg: $RS_FFMPEG"
    else
        echo "未找到 FFmpeg 开发文件。请先运行 ./scripts/install-deps.sh" >&2
        echo "（或把完整 FFmpeg 解包到 $RS_FFMPEG）" >&2
        exit 1
    fi
fi

echo "==> FFmpeg $(pkg-config --modversion libavcodec) / $(pkg-config --modversion libavformat)"
echo "==> cargo $(cargo --version)"
echo "==> 构建（$PROFILE）"

cargo build "${FLAGS[@]}" "$@"

BIN="target/${PROFILE}/RS-player"
echo
echo "==> 完成: $BIN ($(du -h "$BIN" | cut -f1))"
echo "    运行: $BIN [文件]"
