# Winc Android Plugin

Android plugin for [Winc](https://github.com/DEEIX-AI/Winc) (`loshine.android`). It is being built one feature at a time, starting with a Logcat that matches Android Studio.

[插件中文文档](plugins/android/README.zh-CN.md) · [Plugin Documentation (English)](plugins/android/README.md)

## Repository Layout

This repository follows the [Winc v1 Plugin Specification](https://github.com/DEEIX-AI/winc-registry/blob/main/docs/plugins/README.md):

```text
plugins/
└── android/
    ├── plugin.json
    ├── README.md
    ├── README.zh-CN.md
    ├── CHANGELOG.md
    ├── LICENSE*
    ├── icons/
    ├── locales/
    └── logcat/          # Launch scripts, checksums and bin/, the local builds (not in Git)
logcat/                  # Rust source of Logcat, build script and tests
release.sh               # Prepares the files of a GitHub release
```

## Local Development & Verification

Logcat is written in Rust. Build it on macOS before loading the plugin from this folder, and again after changing `logcat/src`. The launch scripts use the local build when there is one:

```sh
sh logcat/build.sh
```

This needs Rust 1.92 or later from [rustup](https://rustup.rs) with the targets below, and `mingw-w64` for Windows. To build for one platform only, name it: `sh logcat/build.sh macos`.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-pc-windows-gnu
```

Run the checks and tests:

```sh
sh logcat/test.sh
```

After changing the dependencies, update their licenses:

```sh
python3 logcat/licenses.py
```

Validate the plugin with the Winc CLI:

```sh
winc plugin check plugins/android
```

Pack an installable ZIP:

```sh
winc plugin pack plugins/android
```

Or load `plugins/android` directly in Winc via **Settings › Plugins › Add Plugin › Load Development Plugin**.

## Release

The plugin itself contains no programs. When Logcat is opened for the first time or after an update, [logcat.sh](plugins/android/logcat/logcat.sh) or [logcat.ps1](plugins/android/logcat/logcat.ps1) downloads the program for the current system from the GitHub release of this repository and checks it against [checksums.txt](plugins/android/logcat/checksums.txt).

After raising the version in `plugin.json`, updating the changelog and committing, run:

```sh
sh release.sh
```

This tests and builds Logcat, writes the files to upload to `dist/` and updates `checksums.txt`, then prints the commands to commit, tag and publish them. Finally, set the new `version` and `commit` in [winc-registry](https://github.com/DEEIX-AI/winc-registry/blob/main/.github/CONTRIBUTING.md).

## License

Copyright 2026 Long Shuai (loshine). Licensed under the [Apache License 2.0](LICENSE). Parts are ported from Android Studio and the IntelliJ Platform, see [LICENSE-THIRD-PARTY.md](plugins/android/LICENSE-THIRD-PARTY.md).
