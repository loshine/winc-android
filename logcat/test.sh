#!/bin/sh
# 检查 Logcat 的代码并运行测试。
set -e
cd "$(dirname "$0")"
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
sh test_launcher.sh
