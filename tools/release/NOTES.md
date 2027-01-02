RERA21 0.0.5 新增 IPv4 和 IPv6 局域网直连、内置 BIK 影片播放和官网更新检查，改进了移动端触控、战役脚本、遭遇战开局、视野和索敌。此次还修复了机场补弹后的维修与扣费、车辆进出维修厂和坦克碉堡、桥面步兵站位、重型车辆减速、导弹光照、磁电坦克牵引和选中语音。建筑遮挡单位标记默认开启，已有设置继续生效。

RERA21 0.0.5 adds IPv4 and IPv6 LAN play, built-in BIK playback and update checks. It improves touch controls, campaign scripts, skirmish starts, visibility and targeting. Fixes cover airfield repairs and billing, facility entry, bridge infantry, heavy vehicle braking, missile lighting, Magnetron lifts and unit responses. Markers for units behind buildings now default to on and respect saved preferences.

**存档提醒**　遭遇战的开局规则已变更，请保留原版本以继续已有的遭遇战存档。

**Save compatibility** — Keep your previous version to finish existing skirmish saves. The opening rules have changed.

| Platform / 系统 | Download / 下载 |
| --- | --- |
| Windows x64 | `windows-x64.zip` |
| macOS Apple Silicon | `macos-arm64.dmg` |
| macOS Intel | `macos-x64.dmg` |
| Linux x64 | `linux-x64.tar.gz` |
| Source / 源码 | `source.tar.gz` |

Game data is not bundled. Import your files or choose **Get game files** on first launch. Keep the suggested link, enter your own direct HTTPS ZIP link or restore the default before downloading. Extract the archive or copy both apps from the disk image before launch. BIK playback is built in. Keep the movie archives with the game files. macOS apps are ad-hoc signed and have not been notarized by Apple. Linux uses native Wayland by default and requires Vulkan drivers and ALSA. Set `RERA21_WINDOW_BACKEND=x11` to use X11 or XWayland.

客户端不含游戏素材，请先解压或从磁盘映像复制两个应用，首次启动时导入自备文件或选择「获取游戏文件」。已内置 BIK 播放功能，请保留影片资源包。macOS 应用采用本地签名，未经 Apple 公证。Linux 默认使用原生 Wayland，需要 Vulkan 驱动和 ALSA。使用 X11 或 XWayland 时请设置 `RERA21_WINDOW_BACKEND=x11`。

## File verification / 文件校验

Use `SHA256SUMS` for integrity checks. `MD5SUMS` is provided for compatibility. `BUILDINFO.json` lists sizes, both digests, the source commit and the UTC time recorded for each archive on its build runner.

建议使用 SHA-256 校验，另提供 MD5 便于比对。下表的时间取自各构建机器生成的归档文件。源码校验值对应带版本号的独立源码包，GitHub 自动生成的源码链接不在表内。

| File / 文件 | Packaged (UTC) / 打包时间 | MD5 |
| --- | --- | --- |
