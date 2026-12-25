#!/bin/sh
# 在 macOS 与 Linux 上启动插件的程序，第一个参数是 checksums.txt，其余原样传给程序。
# 首次使用或更新后，先从 GitHub 下载适合本机的程序，并核对随插件发布的校验值。
checksums=$1
shift
# 内部使用的 --install 表示只下载，由列表命令在后台启动。
command=$1

# Winc 的对话框从这些命令的输出读取列表。它最多等待约 10 秒，不显示错误信息，因此说明也作为一行列出。
case $1 in
    devices | variants) is_list=true ;;
    *) is_list=false ;;
esac

note() {
    printf ':\t⚠ %s\n' "$1"
    exit 0
}
fail() {
    if $is_list; then note "$1"; fi
    echo "$1" >&2
    # 告诉等待后台下载的进程。
    if [ "$command" = --install ]; then echo "$1" >"$folder/failed"; fi
    exit 1
}

case $(uname -s) in
    Darwin) os=macos ;;
    *) os=$(uname -s | tr '[:upper:]' '[:lower:]') ;;
esac
case $(uname -m) in
    arm64) arch=aarch64 ;;
    amd64) arch=x86_64 ;;
    *) arch=$(uname -m) ;;
esac

# 开发插件时直接使用 build.sh 编译的程序。
built=$(dirname "$0")/bin/winc-android-$os-$arch
[ -x "$built" ] && exec "$built" "$@"

line=$(grep -e "-$os-$arch\.gz\$" "$checksums") || fail "The Android plugin is not available for $os $arch."
expected=${line%% *}
archive=${line##* }
name=${archive%.gz}
version=${name#winc-android-}
version=${version%"-$os-$arch"}

if [ -n "$WINC_ANDROID_HOME" ]; then
    folder=$WINC_ANDROID_HOME/bin
elif [ "$os" = macos ]; then
    folder="$HOME/Library/Application Support/winc-android/bin"
else
    folder=${XDG_CONFIG_HOME:-$HOME/.config}/winc-android/bin
fi
program=$folder/$name

install() {
    url=https://github.com/loshine/winc-android/releases/download/v$version/$archive
    mkdir -p "$folder" || exit 1
    temp=$(mktemp -d "$folder/download.XXXXXX") || fail "$folder cannot be written."
    trap 'rm -rf "$temp"' EXIT
    trap 'exit 1' HUP INT TERM

    # 网络不通时，用户可以自行下载并放到这里。
    if [ -f "$folder/$archive" ]; then
        mv "$folder/$archive" "$temp/$archive"
    else
        # 标准输出留给程序：Winc 会把它当作设备列表。
        echo "Downloading the Android plugin $version for $os $arch
$url" >&2
        if [ -t 2 ]; then progress=--progress-bar; else progress=--silent; fi
        curl --fail --location --proto '=https' --connect-timeout 20 --show-error "$progress" --output "$temp/$archive" "$url" ||
            fail "
The Android plugin could not be downloaded. Check your network and try again.
You can also download the file above in a browser and move it to:
$folder"
    fi

    if command -v sha256sum >/dev/null; then
        actual=$(sha256sum <"$temp/$archive")
    else
        actual=$(shasum -a 256 <"$temp/$archive")
    fi
    [ "${actual%% *}" = "$expected" ] || fail "The downloaded file is damaged or was modified. Try again."

    gzip -dc "$temp/$archive" >"$temp/$name" && chmod +x "$temp/$name" && mv "$temp/$name" "$program" || exit 1
    # 删除旧版本，正在运行的不受影响。0.2 及更早的版本名为 logcat。
    for old in "$folder"/winc-android-* "$folder"/logcat-*; do
        [ "$old" = "$program" ] || rm -f "$old"
    done
    # 被强行结束的下载来不及清理。
    find "$folder" -maxdepth 1 -name 'download.*' -mmin +60 -exec rm -rf {} +
    rm -rf "$temp" "$folder/failed" "$folder/installing"
    trap - EXIT HUP INT TERM
}

# 后台下载不随本进程结束。很快完成时照常列出，否则先告诉用户。
install_in_background() {
    mkdir -p "$folder" || exit 1
    pid=$(cat "$folder/installing" 2>/dev/null)
    if [ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null; then
        rm -f "$folder/failed"
        # 对话框关闭或超时后，Winc 会结束整个进程组。macOS 没有 setsid，任务控制同样使它单独成组。
        if command -v setsid >/dev/null; then
            setsid sh "$0" "$checksums" --install </dev/null >/dev/null 2>&1 &
        else
            set -m
            sh "$0" "$checksums" --install </dev/null >/dev/null 2>&1 &
            set +m
        fi
        echo $! >"$folder/installing"
    fi
    waited=0
    while [ ! -x "$program" ]; do
        [ ! -e "$folder/failed" ] || note "The Android plugin could not be downloaded. Open Logcat to see why."
        [ $waited -lt 7 ] || note "Downloading the Android plugin. Open this again in a minute."
        sleep 1
        waited=$((waited + 1))
    done
    rm -f "$folder/installing"
}

if [ ! -x "$program" ]; then
    if $is_list; then install_in_background; else install; fi
fi
[ "$command" != --install ] || exit 0
exec "$program" "$@"
