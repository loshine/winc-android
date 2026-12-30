#!/bin/sh
# 编译各平台的程序并写入插件的 launcher/bin 目录，需要 macOS、rustup 与各目标的标准库。改动 src 后须重新运行。
# 参数为要编译的平台（macos、linux、windows），默认全部。Windows 还需要 mingw-w64。
set -e
root=$(cd "$(dirname "$0")" && pwd)
bin=$root/../plugins/android/launcher/bin
[ $# -gt 0 ] || set -- macos linux windows
cd "$root"

targets=
for platform; do
    case $platform in
        macos) targets="$targets aarch64-apple-darwin x86_64-apple-darwin" ;;
        linux) targets="$targets x86_64-unknown-linux-musl aarch64-unknown-linux-musl" ;;
        windows) targets="$targets x86_64-pc-windows-gnu" ;;
        *)
            echo "未知平台 $platform" >&2
            exit 1
            ;;
    esac
done

# 不把本机的用户目录写进程序。
export RUSTFLAGS="--remap-path-prefix=$HOME=~"
# musl 的标准库自带 C 库，用 Rust 自带的链接器即可得到不依赖系统库的程序。
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
cargo build --release --locked $(printf -- '--target %s ' $targets)

# 先删除旧文件：直接覆盖会使正在运行的程序崩溃。
put() {
    rm -f "$bin/$2"
    cp "target/$1" "$bin/$2"
}

mkdir -p "$bin"
for platform; do
    case $platform in
        macos)
            for arch in aarch64 x86_64; do
                put "$arch-apple-darwin/release/winc-android" "winc-android-macos-$arch"
            done
            ;;
        linux)
            for arch in x86_64 aarch64; do
                put "$arch-unknown-linux-musl/release/winc-android" "winc-android-linux-$arch"
            done
            ;;
        windows) put x86_64-pc-windows-gnu/release/winc-android.exe winc-android-windows-x86_64.exe ;;
    esac
done
