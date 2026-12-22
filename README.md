# Winc Android Plugin

Declarative Android development plugin for [Winc](https://github.com/DEEIX-AI/Winc) (`loshine.android`), providing Gradle build & run, ADB device debugging, and Android Emulator (AVD) management.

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
    ├── LICENSE
    ├── icons/
    └── locales/
```

## Local Development & Verification

Validate the plugin with the Winc CLI:

```sh
winc plugin check plugins/android
```

Pack an installable ZIP:

```sh
winc plugin pack plugins/android
```

Or load `plugins/android` directly in Winc via **Settings › Plugins › Add Plugin › Load Development Plugin**.

## License

MIT — see [LICENSE](LICENSE).
