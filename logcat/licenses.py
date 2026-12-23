#!/usr/bin/env python3
"""把编译进 Logcat 的 crate 的许可证写入插件目录。改动 Cargo.toml 的依赖后须重新运行。"""

import json
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent
OUTPUT = ROOT.parent / "plugins/android/LICENSE-RUST-CRATES.txt"
TARGETS = ["aarch64-apple-darwin", "x86_64-unknown-linux-musl", "x86_64-pc-windows-gnu"]


def crates(target):
    """各 crate 的名称与版本，不含只在编译时使用的。"""
    command = ["cargo", "tree", "--locked", "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}", "--target", target]
    lines = subprocess.run(command, cwd=ROOT, check=True, capture_output=True, text=True).stdout.splitlines()
    return {tuple(line.split()[:2]) for line in lines if line}


def license_file(folder):
    """双重许可的 crate 选用 MIT。"""
    files = sorted(file for file in folder.iterdir() if file.name.upper().startswith("LICENSE"))
    return next((file for file in files if "MIT" in file.name.upper()), files[0])


def main():
    used = set().union(*map(crates, TARGETS))
    command = ["cargo", "metadata", "--locked", "--format-version", "1"]
    metadata = json.loads(subprocess.run(command, cwd=ROOT, check=True, capture_output=True).stdout)
    texts = {}
    for package in sorted(metadata["packages"], key=lambda package: package["name"]):
        if package["source"] and (package["name"], "v" + package["version"]) in used:
            text = license_file(Path(package["manifest_path"]).parent).read_text("utf-8").strip()
            texts.setdefault(text, []).append(f"{package['name']} {package['version']} ({package['repository']})")
    parts = ["The Logcat programs in this plugin include the Rust crates below."]
    parts += ["\n".join(names) + "\n\n" + text for text, names in texts.items()]
    OUTPUT.write_text(f"\n\n{'=' * 80}\n\n".join(parts) + "\n", "utf-8")
    print(f"{len(used) - 1} crates, {OUTPUT}")


main()
