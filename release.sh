#!/bin/sh
# 编译各平台的程序，压缩后放到 dist，并把校验值写入插件。只改动文件，不提交也不发布。
# 版本取自 plugin.json。启动脚本按校验值核对下载的文件，因此上传的必须是同一次生成的文件。
set -e
cd "$(dirname "$0")"
plugin=plugins/android
version=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$plugin/plugin.json")
if [ -n "$(git status --porcelain)" ]; then
    echo "有未提交的改动，请先提交，以便发布的程序能对应到某个提交" >&2
    exit 1
fi
if git rev-parse -q --verify "refs/tags/v$version" >/dev/null; then
    echo "v$version 已经发布过，请先提高 plugin.json 中的版本号" >&2
    exit 1
fi

sh logcat/test.sh
sh logcat/build.sh

rm -rf dist
mkdir dist
for target in macos-aarch64 macos-x86_64 linux-aarch64 linux-x86_64 windows-x86_64.exe; do
    gzip -9nc "$plugin/logcat/bin/logcat-$target" >"dist/logcat-$version-$target.gz"
done
(cd dist && shasum -a 256 ./*.gz | sed 's# \./# #') >"$plugin/logcat/checksums.txt"
cp "$plugin/LICENSE-RUST-CRATES.txt" dist
winc plugin check "$plugin"

cat <<EOF

已生成 dist 与 $plugin/logcat/checksums.txt。确认后提交并发布：

git commit -am "chore: release $version"
git tag v$version
git push origin main v$version
gh release create v$version dist/* --title v$version
EOF
