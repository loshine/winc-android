#!/bin/sh
# 测试 plugins/android/launcher/launch.sh：以假的 uname 与 curl 模拟各平台和网络情况。
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
mkdir "$temp/plugin" "$temp/server" "$temp/tools"
cp "$root/plugins/android/launcher/launch.sh" "$temp/plugin"

printf '#!/bin/sh\n[ "$1" = -s ] && echo "$TEST_OS" || echo "$TEST_ARCH"\n' >"$temp/tools/uname"
cat >"$temp/tools/curl" <<'EOF'
#!/bin/sh
echo "$@" >>"$TEST_ROOT/requests"
[ -z "$TEST_OFFLINE" ] || exit 6
[ -z "$TEST_SLOW" ] || sleep "$TEST_SLOW"
while [ $# -gt 1 ]; do
    [ "$1" = --output ] && output=$2
    shift
done
cp "$TEST_ROOT/server/${1##*/}" "$output"
EOF
chmod +x "$temp/tools/uname" "$temp/tools/curl"
export TEST_ROOT="$temp" PATH="$temp/tools:$PATH"

# 生成某个版本的下载文件与校验值，程序只输出自己的名称与参数。
publish() {
    rm -f "$temp"/server/*
    for target in macos-aarch64 macos-x86_64 linux-aarch64 linux-x86_64; do
        printf '#!/bin/sh\necho "%s"\nprintf "<%%s>" "$@"\n' "$1-$target" | gzip -nc >"$temp/server/winc-android-$1-$target.gz"
    done
    (cd "$temp/server" && shasum -a 256 -- *) >"$temp/plugin/checksums.txt"
}
launch() {
    WINC_ANDROID_HOME="$temp/home dir" sh "$temp/plugin/launch.sh" "$temp/plugin/checksums.txt" "$@"
}
run() {
    launch --project "/a b" --sdk "" 2>&1
}
installed() {
    (cd "$temp/home dir/bin" && echo *)
}
expect() {
    case $2 in
        *"$3"*) ;;
        *)
            printf '失败：%s\n期望包含：%s\n实际：%s\n' "$1" "$3" "$2" >&2
            exit 1
            ;;
    esac
}

publish 1.0.0
for case in Darwin/arm64/macos-aarch64 Darwin/x86_64/macos-x86_64 Linux/aarch64/linux-aarch64 Linux/x86_64/linux-x86_64 Linux/amd64/linux-x86_64; do
    TEST_OS=${case%%/*}
    target=${case##*/}
    TEST_ARCH=${case#*/}
    TEST_ARCH=${TEST_ARCH%/*}
    export TEST_OS TEST_ARCH
    rm -rf "$temp/home dir" "$temp/requests"
    expect "下载 $case" "$(run)" "1.0.0-$target
<--project></a b><--sdk><>"
    expect "地址 $case" "$(cat "$temp/requests")" "/releases/download/v1.0.0/winc-android-1.0.0-$target.gz"
    expect "只留下程序 $case" "[$(installed)]" "[winc-android-1.0.0-$target]"
done

rm -rf "$temp/home dir"
output=$(launch 2>/dev/null)
expect "下载提示不写到标准输出" "[$output]" "[1.0.0-linux-x86_64
<>]"

rm "$temp/requests"
expect "再次打开" "$(run)" "1.0.0-linux-x86_64"
[ ! -e "$temp/requests" ] || expect "不重复下载" "$(cat "$temp/requests")" "没有请求"

publish 1.1.0
expect "断网" "$(TEST_OFFLINE=1 run || true)" "could not be downloaded"
expect "断网时保留旧版本" "[$(installed)]" "[winc-android-1.0.0-linux-x86_64]"
cp "$temp/server/winc-android-1.1.0-linux-x86_64.gz" "$temp/home dir/bin"
touch "$temp/home dir/bin/logcat-0.2.0-linux-x86_64"
expect "手动下载" "$(TEST_OFFLINE=1 run)" "1.1.0-linux-x86_64"
expect "删除旧版本" "[$(installed)]" "[winc-android-1.1.0-linux-x86_64]"

rm -rf "$temp/home dir"
expect "列表命令下载后照常列出" "$(launch devices 2>&1)" "1.1.0-linux-x86_64
<devices>"
expect "后台下载只留下程序" "[$(installed)]" "[winc-android-1.1.0-linux-x86_64]"
rm -rf "$temp/home dir"
expect "列表命令断网" "[$(TEST_OFFLINE=1 launch variants 2>/dev/null)]" "[:	⚠ The Android plugin could not be downloaded. Open Logcat to see why.]"
rm "$temp/requests"
expect "列表命令下载较慢" "[$(TEST_SLOW=10 launch devices 2>/dev/null)]" "[:	⚠ Downloading the Android plugin. Open this again in a minute.]"
expect "下载期间再次打开" "$(launch devices 2>&1)" "1.1.0-linux-x86_64"
expect "不同时下载两次" "[$(grep -c . "$temp/requests")]" "[1]"
expect "较慢的下载只留下程序" "[$(installed)]" "[winc-android-1.1.0-linux-x86_64]"

publish 1.2.0
echo changed | gzip -c >"$temp/server/winc-android-1.2.0-linux-x86_64.gz"
expect "校验失败" "$(run || true)" "damaged or was modified"
expect "不留下被改动的文件" "[$(installed)]" "[winc-android-1.1.0-linux-x86_64]"

TEST_ARCH=riscv64
expect "不支持的平台" "$(run || true)" "not available for linux riscv64"
echo "启动脚本测试通过"
