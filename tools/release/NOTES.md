## RERA21 · First public release / 首个公开版本

This early playable build includes separate Red Alert 2 and Yuri’s Revenge launchers. Extract the archive first. On macOS, copy both apps from the disk image to a writable folder. Scan for your game files or import a folder or ZIP at first launch. Game data is not included.

本版提供红警 2 和尤里的复仇两个启动入口。请先解压，macOS 用户请将两个应用复制到可写目录。首次启动可选择扫描本机或手动导入文件夹、ZIP。客户端不含游戏素材，需自备。战役和部分游戏机制仍在完善中。

| Platform / 系统 | Download / 下载 |
| --- | --- |
| Windows x64 | `windows-x64.zip` |
| macOS Apple Silicon | `macos-arm64.dmg` |
| macOS Intel | `macos-x64.dmg` |
| Linux x64 | `linux-x64.tar.gz` |
| Source / 源码 | `source.tar.gz` |

Videos require FFmpeg. macOS apps are ad-hoc signed and have not been notarized by Apple. Linux requires X11 or XWayland, Vulkan drivers and ALSA.

影片需另装 FFmpeg。macOS 应用采用本地签名，未经 Apple 公证。Linux 需要 X11 或 XWayland、Vulkan 驱动和 ALSA。

## File verification / 文件校验

Use `SHA256SUMS` for integrity checks. `MD5SUMS` is provided for compatibility. `BUILDINFO.json` lists sizes, both digests, the source commit and the UTC time recorded for each archive on its build runner.

建议使用 SHA-256 校验，另提供 MD5 便于比对。下表的时间取自各构建机器生成的归档文件。源码校验值对应带版本号的独立源码包，GitHub 自动生成的源码链接不在表内。

| File / 文件 | Packaged (UTC) / 打包时间 | MD5 |
| --- | --- | --- |
