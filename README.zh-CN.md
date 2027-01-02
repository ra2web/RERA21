# RERA21 · 开源 Rust RTS 引擎（红警2 / 尤里的复仇）

<img width="536" alt="RERA21 开源即时战略游戏引擎" src="https://github.com/user-attachments/assets/c200bcb8-9281-4db8-915a-97fcc2419bee">

[![加入 WannaFire Discord 社区](https://img.shields.io/badge/Discord-WannaFire-5865F2?logo=discord&logoColor=white)](https://discord.gg/FXsCHWu8x8) ![QQ群 300804960](https://img.shields.io/badge/QQ%E7%BE%A4-300804960-007ACC?logo=qq&logoColor=white)

[English](README.md) · **简体中文** · [在 macOS 上试玩](#在-macos-上试玩) · [MIT 许可证](LICENSE) · [提交问题](https://github.com/ra2web/RERA21/issues/new) · [发起 PR](https://github.com/ra2web/RERA21/compare)

**RERA21 是 RA2WEB 团队用 Rust 独立开发的开源即时战略（RTS）游戏引擎。** 引擎代码采用 MIT 许可证。

**《命令与征服：红色警戒2》（红警2）和《尤里的复仇》双模式均已实现。** 原生客户端可在两种模式间切换，两版都支持遭遇战。**盟军和苏军的全部 38 关战役均已支持**，其中《红警2》24 关，《尤里的复仇》14 关，另有 2 关训练任务。联机功能也在逐步完善中，欢迎您的体验～

两款游戏的单机遭遇战都已支持 **160 席**。选一张随机地图，就能和 **159 名 AI** 同场对战或组队。在另一场压力测试中，客户端实现了 **2 万个单位同屏**，一次框选全部 2 万名动员兵，就能让他们一起移动。

<table>
  <tr>
    <th width="43%">《尤里的复仇》· 160 席单机大厅</th>
    <th width="57%">《红警2》· 2 万名动员兵同时移动</th>
  </tr>
  <tr>
    <td><a href="https://github.com/user-attachments/assets/3bd5fd26-2f2b-40e5-b023-14515c9f0e2a"><img src="https://github.com/user-attachments/assets/3bd5fd26-2f2b-40e5-b023-14515c9f0e2a" alt="遭遇战大厅显示 160 席已满，其中 159 名电脑玩家，共 20 支小队"></a></td>
    <td><a href="https://github.com/user-attachments/assets/e8fa39a6-7e53-4d0b-9986-92a5f98a75a3"><img src="https://github.com/user-attachments/assets/e8fa39a6-7e53-4d0b-9986-92a5f98a75a3" alt="2 万名动员兵收到同一条移动指令后向集结点靠拢"></a></td>
  </tr>
</table>

请使用你拥有或获准使用的游戏文件。WebAssembly（Wasm）接口支持开局参数校验，也可以[在 Web Worker 中运行串行或并行对战模拟](sdk/web/README.md)。

原生客户端和[网页播放器](sdk/web/README.md#bink-movies)通过 [bik-rs](https://github.com/ra2web/bik-rs) 内置播放 Bink 1 影片和音轨。请保留游戏目录中的影片资源包，无需另装解码器。

## 洁净室开发示例（clean-room） · 逐帧对比坦克上坡

**坦克已经开到坡上，为什么看起来还悬在空中？** 在这项黑盒练习中，测试者固定地图、镜头、车辆朝向和移动指令，只把操作步骤、连续截图和预期表现交给实现者。实现者用 Rust 调整车辆姿态，重放同一组指令，逐帧检查履带何时贴上斜坡、炮管何时回到水平。

旧版只改变了车体中心的高度。现在[车身、炮塔和炮管共用坡面倾角](crates/engine-core/src/art/incline.rs)。对照 34 组坡面样本，车身中心 50 × 50 像素区域内的 RGB 平均绝对误差从 **33.74 降至 23.28**。这个数值只反映局部画面，动作时机要看连续帧。

这里的洁净室练习只依赖输入和可见结果。

<details>
<summary>另外三个测试场景 · 车辆碾压、修桥和围墙遮挡</summary>

- **车辆碾压**　以首次移动为起点，观察战斗要塞前端在接触目标时是否抬起，再检查后续帧中车身何时落回地面。
- **工程师修桥**　旧版的坦克能开过画面中的缺口。修复后，[桥面和护栏](crates/engine-core/src/decor/bridges.rs)随可通行状态一起恢复。
- **围墙遮挡**　在兵营前接出丁字墙。落墙前后，参照画面的柱帽处有 210 个像素发生变化。旧版只有 41 个，修复后为 204 个。统计区域为 22 × 12 像素，任一 RGB 通道变化超过 20 即计入。再把墙放到建筑后方，确认[深度判断](crates/engine-core/src/canvas/depth.rs)在反方向也正确。

</details>

<details>
<summary>查看像素测量方法和固定步进截图命令</summary>

我们在参照客户端和修复前后的 RERA21 中运行同一场景。坡面测试在水平方向最多移动 1 像素、垂直方向最多移动 2 像素来对齐画面。只统计两端出生点一致的样本，排除了两处被移到邻格的出生点。配对时按地图位置和高度选择画面，两端帧号可以不同。

下面的命令以固定种子运行 120 步并保存一张本地图像。请先[安装运行环境](#在-macos-上试玩)。复查具体场景时，还要固定地图、初始位置和操作序列。

~~~sh
mkdir -p artifacts
printf '0 fixed-step\n' > artifacts/capture.txt
./tools/desktop.sh --assets "/path/to/game" --profile yuri --direct --seed 42 \
  --offscreen --frames 120 --script artifacts/capture.txt --snapshot artifacts/frame.png
~~~

</details>

<details>
<summary>查看两张早期客户端全景截图</summary>

<a href="https://github.com/user-attachments/assets/5b7ddf0a-3bc6-4999-969a-2c8872b0358a"><img width="320" alt="RERA21 开发版实机截图 1" src="https://github.com/user-attachments/assets/5b7ddf0a-3bc6-4999-969a-2c8872b0358a"></a> <a href="https://github.com/user-attachments/assets/6f8796df-9aad-47c2-910a-3de8cc65be9d"><img width="320" alt="RERA21 开发版实机截图 2" src="https://github.com/user-attachments/assets/6f8796df-9aad-47c2-910a-3de8cc65be9d"></a>

</details>

## 在 macOS 或 Linux 上试玩

用 [rustup](https://rustup.rs/) 安装 Rust，在仓库根目录运行以下命令。将 `/path/to/game` 换成游戏资料目录的绝对路径。首次运行会编译原生客户端。

~~~sh
cargo fetch --locked
./tools/desktop.sh --assets "/path/to/game" --profile yuri
~~~

Linux 下默认使用原生 Wayland 和 Vulkan，请在已设置 `WAYLAND_DISPLAY`（或 `WAYLAND_SOCKET`）的 Wayland 会话中启动。不会自动回退；如需使用 X11 或 XWayland，请设置 `RERA21_WINDOW_BACKEND=x11`，并确认 `DISPLAY` 已设置。此设置不影响 `--offscreen`。

Linux 默认启用 wgpu 的适配器一致性检查。若要测试未报告一致性版本的实验性 Vulkan 驱动，可显式设置 `WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER=1`。

| 游戏 | 启动参数 | 必需的 MIX 资源包 |
| --- | --- | --- |
| 红色警戒2 | `--profile ra2` | `language.mix`、`ra2.mix`、`multi.mix` |
| 尤里的复仇 | `--profile yuri` | `langmd.mix`、`ra2md.mix`、`multimd.mix` |

还没有配置游戏资源时，可以直接运行 `./tools/desktop.sh`。首次启动时，可以选择游戏文件夹或 ZIP，也可以直接将文件夹、MIX 文件或 ZIP 拖进窗口。玩《尤里的复仇》需要上表的两套文件。两套文件可以放在同一个目录，也可以按任意顺序分别添加。核对来源后选择要启动的游戏。客户端会直接使用原文件夹，只有确认启动后才会解压 ZIP。

点击「自动查找本机游戏」后，客户端会按以下顺序在本机只读查找。

1. 历史校验通过的资源目录、Steam 自定义游戏库、EA 安装设置和 Windows 注册表中的安装记录。
2. 启动器旁的资源目录、Games、Westwood、应用程序、Program Files 等常用位置，再查询 macOS 用户目录下的 Spotlight 索引或 Windows Search。
3. 桌面、下载、文档和常见解压目录。自动扫描只查找已解压的游戏文件。

目录搜索最多向下查找三层，分别为各个用户目录分配扫描额度。客户端跳过目录链接，系统索引不可用时会继续查找。扫描可随时取消，结果会标明来源，不会上传。找到多份资源时，客户端优先选择同时包含两个版本的完整目录。你可以更换选中的来源，也可以暂不添加资料片。

「更多选项」保留本地资源、从网址下载、资源管理和 MOD 管理。可以直接使用游戏目录、导入副本或填写有权使用的 HTTPS ZIP 直链。ZIP、基础及战役资源、可选影片包各限 1 GiB。红警 2 请保留 `movies01.mix` 和 `movies02.mix`，尤里的复仇请保留 `movmd03.mix`。超出限制时可以解压后直接使用原目录。

红警 2 的战役字幕使用 `subtitle.txt`，尤里的复仇使用 `subtitlemd.txt`。如有独立字幕文件，请保留在游戏目录中。当前版本没有对应字幕时，影片会继续播放。

校验通过后，客户端会记住本地资源位置，方便下次离线启动，不保存下载网址。在主菜单选择「遊戲資源」或用 `--manage-assets` 启动，即可切换、校验或移除资源。解除目录关联不会删除原始文件。导入副本存放在 `~/.config/rera21/game-data/packs` 或 `$RERA21_CONFIG_DIR/game-data/packs` 下。

加上 `--direct` 可跳过大厅直接进入遭遇战。也可以设置 `RERA21_ASSETS` 环境变量来指定资源目录。请保留完整的游戏安装文件，以便读取地图、美术和音频。详见[游戏配置](crates/profiles/src/classic.rs)和[资源加载逻辑](crates/engine-core/src/library.rs)。

遭遇战大厅会自动保存已确认的地图、模式、玩家和电脑席位、速度、资金、部队数及规则选项。每个游戏版本和模组单独保存。取消选图会保留原来的地图，设为「随机」的项目每局重新分配。

**随机地图与地图管理**　红警 2 和尤里的复仇都可以从「单人游戏 → 遭遇战 → 选择地图」打开以下功能。

- **随机地图**　选择 2 至 160 席，选择内陆、群岛、大陆或河谷，再调整气候、水域、起伏、植被、矿量、城镇和科技建筑。开启平民及车辆时会同时启用城镇。每个出生点附近有两片黄金矿区，各有一根居中的矿柱。旧版地图种子保留原布局。再按一次「随机地图」可更换种子。点击种子框，输入十进制数字后按 Enter 可复现布局。按「使用地图」才会更新房间。
- **保存与导出**　「存入地图库」保存当前生成的地图。「导出地图」可另存为独立的 `.map` 文件。请使用新文件名。超过 8 席或超出传统矿物坐标范围的地图需要支持扩展格式的 RERA21 客户端，重新打开时请从「地图管理」导入。
- **地图管理**　「我的地图」可打开本机目录。也可选择「搜索目录」递归查找，或在「在线地图」输入 HTTPS 服务器根地址或 JSON 清单地址。按名称筛选，导入后选取并按「使用地图」。副本按内容去重，移除时移入地图库内的 `Trash`，原件不变。请只使用可信来源的地图，地图可能包含自定义规则。

默认地图库在配置目录下的 `maps/ra2` 和 `maps/yuri`。两个版本均接受 `.map`、`.mpr` 和本地 `.mmx` 地图包，尤里还接受 `.yrm`。服务器根地址默认读取 `maps/manifest.json`。文件路径相对于清单所在目录，需同源且能直接下载。单张地图最大 8 MiB。建议在每项提供 `bytes` 和 `sha256` 供客户端核验。

```json
{"items":[{"path":"map/valley.map","title":"Valley","playerCount":4}]}
```

**开启 160 席单机遭遇战**　进入「单人游戏 → 遭遇战 → 选择地图 → 随机地图」，选择 160 席并确认使用。[查看《红警2》大厅截图](https://github.com/user-attachments/assets/df975a44-d82d-459d-8c49-9022189b74cc)。原有地图保留原定容量。大房间默认分为 20 队，每队 8 人。可批量修改电脑难度、锁定席位或撤销上次批量操作。滚轮翻页，输入席号按回车定位。前 30 色有名称，之后显示 `#RRGGBB`。

在桌面启动命令后追加 `--map rmg-v3-160-13-0111000.rmg --seed 71 --direct` 可复测同一局开场。文件名内的 13 是地图种子，71 是对战种子。

**局域网联机**　所有人使用同一构建、同一游戏版本和相同地图及 MOD。房主进入「联机 → 局域网联机 → 创建房间」。其他玩家可双击房间，也可从「IP 直连」输入房主的 IPv4 或 IPv6 地址，如 `192.168.1.10` 或 `[fd00::10]:32121`。

请使用玩家之间能互相访问的可信局域网。初始房主使用 32121 端口，TCP 用于对局，UDP 用于发现房间。每位客人还会监听一个临时 TCP 端口，以便接任房主时其他玩家能连入。房间密码用于入场验证，对局数据未加密。

房主计入 **12 个真人名额**。要让 12 人共同迎战 148 个 AI，在房间里选择 160 席随机地图，点击「合作对抗 AI」。真人进入第 1 队，其他席位由第 2 队的电脑填满。更改地图或设置后，客人需重新准备。

**对战中**，点击战场右上角的「网络状态 +」，可查看房主、发送窗口以及每位玩家的往返延迟、落后逻辑步数和收发速率。房主可点击「移交房主 → 确认移交并留在对局」，以客人身份继续游戏。房主掉线时，游戏自动尝试恢复。两种情况都从原房主的下一席开始，按顺序选出首位在线玩家接任。

以各端最近一次共同确认的真人名单为准。名单有三人或更多时，需过半玩家保持连接才能恢复对局。若只剩两人且双方断连，原房主让位，由客人接管。若剩余玩家无法重新连通，或各端的指令记录、对局状态不一致，游戏会停止恢复。

读取存档不会覆盖常用的大厅设置。用 `--map` 或 `--campaign` 启动时，大厅里的修改只在本次运行期间保留。用 `--speed` 指定的速度优先于已保存的速度，导入游戏资源后仍然生效。

对战中，将鼠标移到画面边缘或角落即可滚动地图。macOS 客户端默认将鼠标限制在游戏画面内。按住 Command 可暂时释放鼠标，按 Command+G 可切换捕获开关。打开暂停菜单或切换应用时也会释放鼠标。

### 可选的资源下载清单

构建桌面客户端时，可以通过环境变量或 GitHub Actions 的同名仓库变量配置「获取游戏文件」。留空时，客户端显示「查看获取方法」。打开引导、查找本机文件和使用已保存的资源启动游戏都不会请求清单。

| 变量 | 含义 |
| --- | --- |
| `RERA21_RESOURCE_CATALOG_URL` | 已签名清单的 HTTPS 直链 |
| `RERA21_RESOURCE_PUBLIC_KEY` | 32 字节 Ed25519 原始公钥的标准 Base64 编码 |
| `RERA21_RESOURCE_CHANNEL` | 可选，默认 `stable`。允许 1 至 64 个 ASCII 字母、数字、点、下划线或连字符 |

这些值可以从客户端读取。请勿放入凭据或签名私钥。只列出获准分发的文件。要更换下载镜像，在原地址发布重新签名的清单即可。更换清单地址或公钥需要重新构建。

红警 2 和尤里资料片可使用独立的 ZIP。若尤里包已包含红警 2 基础文件，请在签名清单的 `yuri` 项设置 `includes_ra2` 为 `true`，默认值为 `false`。首次安装只需下载一次整合包，即可分别管理两个版本。已选定的本地红警 2 文件会优先使用。客户端检查清单签名、频道和有效期，再显示下载选项。玩家可使用预填地址，也可输入或粘贴自己的 HTTPS ZIP 直链，随时恢复默认。确认后才开始下载，不接受重定向。清单内的地址会按签名清单校验文件大小和 SHA-256。自定义地址会单独标明，客户端会检查大小上限和游戏文件是否匹配。请只使用可信来源。未配置清单时仍可手动从网址导入。

详见[清单字段和签名格式](README.md#optional-download-catalog)。在已安装 Node.js 和 OpenSSL 的环境中，运行 `python3 tools/test-resource-catalog.py` 可使用临时密钥和合成 ZIP 做本机 HTTPS 测试。

## 可以用 RERA21 做商业游戏吗？

**可以。** 你可以用 RERA21 开发开源游戏、发行闭源商业 RTS，或接入自己的对战平台。分发引擎副本或其中的重要部分时，请保留 [MIT 许可证](LICENSE)中的版权和许可声明。自己的项目是否开源，由你决定。

游戏文件由玩家另行提供。文中的截图用于展示测试结果，第三方代码和游戏内容仍适用各自的许可。

## 实测规模与后续目标

| 场景 | 已实现 | 验证方式 |
| --- | --- | --- |
| 单机遭遇战 | **160 席**，1 名玩家和 159 名 AI | 在随机地图上填满 20 支 8 人小队并进入对局。 |
| 同屏单位 | **2 万个单位** | 在独立测试地图上以 3840 × 2160 分辨率、50% 缩放连续绘制 502 帧，每帧均显示 2 万名动员兵。框选全军后，一条移动指令传到了全部单位。 |

以下是仍在验证的目标。

| 场景 | 设计目标 | 如何验证 |
| --- | --- | --- |
| 超大地图 | 最大 **1000 × 1000 格**，共 100 万格 | 在调动大规模编队、快速滚动地图时，记录内存占用、寻路耗时和画面卡顿。 |
| 多人联机 | **约 30 名真人玩家**稳定完成一局 | 用独立客户端打完整场，在延迟和丢包条件下检查卡顿、失步和结算差异。 |

### 现代 RTS 引擎如何兼顾流畅度和联机同步？

我们计划让同一个 Rust 模拟核心管理整场对局。渲染和音频只读取状态快照，寻路与 AI 可以并行计算，再由模拟核心按固定顺序应用结果。即使玩家的显示帧率、处理器核心数不同，同一组指令也应产生一致的结果。

验证时，我们会在原生端和 Wasm 端重放相同的指令，逐帧核对状态和事件。哪怕两边最后比分相同，只要中途出现过分歧，现有的[逐帧比较工具](crates/trace/src/lib.rs)就能从记录中找到第一处差异。

## 可以用 AI 参与开发吗？

**非常欢迎。我们鼓励用 AI 开发，也鼓励尽早提交 Pull Request（PR），包括还没做完的草稿。** 你可以用自己熟悉的 AI 编程助手排查问题、写一个能复现故障的测试、改进文档，或动手做一个新功能。

做到一半卡住了，就[发起草稿 PR](https://github.com/ra2web/RERA21/compare)，告诉我们你试过什么、预期发生什么、实际卡在哪里。**测试没通过、接口对不上、合并有冲突，项目组会负责跟进解决。** 哪怕你只找到一个稳定复现问题的方法，也值得提出来。

## 每一份贡献都会署名

**无论有没有代码提交，我们都会为贡献者署名。** 帮忙宣传、做视频、写教程、提交 PR、报告问题、在 Issue 里提供有价值的参考资料、参与测试或翻译文档，都算贡献。

请在 PR 或 Issue 里留下你希望展示的名字或昵称。如果你在其他地方介绍了项目，可以[把链接或简短说明发给我们](https://github.com/ra2web/RERA21/issues/new?title=贡献者署名)。我们会在项目致谢中写明你的名字和所做的贡献。希望匿名也可以告诉我们。

## 开发工具与对战平台接入

主仓库维护一套官方触控方案。桌面、iOS、Android、鸿蒙 NEXT 和 Web 的[官方适配也作为 SDK 接入示例](sdk/README.md)，其中 Android 和鸿蒙仍在实验阶段。其他触控方案请在独立仓库中维护。如需核心开放更多能力，欢迎向主仓库提交 Issue 或 PR，说明使用场景和最小接口需求。

### 如何确认正在运行的版本？

日常构建在主菜单和 `rera21-desktop --version` 中显示 Git 提交号的前八位。直接执行 `cargo build --release` 或手动运行 Actions 也遵循这条规则。源码没有 Git 信息时，主菜单留空。

先通过 PR 将发布改动和 `tools/release/NOTES.md` 合入 `main`。等该次主线推送的 **Repository checks** 通过后，给这次提交打上 `vX.Y.Z` 标签并推送。**Desktop packages** 工作流会在打包前核对提交已进入主线，且该提交的主线检查已通过。无需另建发布分支或同步修改 Cargo 版本。官方发布包必须配置资源清单地址和公钥，发布前还会复核标签是否仍指向同一提交。

工作流通过 `RERA21_RELEASE_VERSION` 注入推送的标签。两个游戏模式、命令行、安装包文件名和发布说明使用同一标签。本地验证发布包时，构建和打包命令都要传入这个变量。启动客户端时再设置变量不会改变标识。运行 `python3 -B tools/release/test_release.py` 可在本地验证版本标识、发布条件和文件清单，不会触发发布。

### 客户端如何检查更新？

点击主菜单的「访问官网」可打开 [rera21.org](https://rera21.org/)。独立运行的桌面正式版进入主菜单后，会在后台读取 [latest.json](https://rera21.org/latest.json)。官网用同一份正式发布清单生成下载页和这个文件。`version` 是三段式版本号，例如 `0.0.10`。发现新版后，主菜单会提示版本号，点击「下载新版」才会打开[官网下载页](https://rera21.org/download/)。客户端不会自动安装文件，也不会打开清单提供的链接。

对战平台可在启动时传入 `--external-updates`，或为客户端进程设置 `RERA21_EXTERNAL_UPDATES=1`。本次运行中，客户端不发起版本查询、不显示更新提示，切换游戏模式后依然有效。玩家仍可手动访问官网。

检查仅在主菜单发起。当前已是最新版时，24 小时后复查。检查失败时，1 小时后重试。检查记录和已发现的新版提示保留到程序退出。开发构建、直接进入对局、脚本运行、网页和移动端均跳过这项检查。

### 怎样快速检查 Rust 代码？

第一条命令只扫描 Rust 源码，不触发编译。遇到较长的数字常量等需人工复核的写法时，脚本会以非零状态退出。第二条命令运行 Clippy，可能需要编译依赖。完整检查用 `./tools/check.sh`，需要 Node.js 22 或更新版本。在 Linux 上编译桌面客户端需要安装 `libasound2-dev` 和 `pkg-config`，另外有一项测试需要中文字体，请安装 `fonts-wqy-microhei` 或 `fonts-noto-cjk`，或者把环境变量 `RERA21_FONT` 设为中文字体文件的路径。客户端不会查找系统里安装的其他字体。只运行部分检查时，把阶段名作为参数传入，例如 `./tools/check.sh test compare-match`。

~~~sh
./tools/check-desktop.sh --source-only
cargo clippy --locked --offline --release --no-deps --all-targets -j1 -p rera21-sim -p rera21-match -p rera21-desktop -p rera21-engine-core -p rera21-client -- -D warnings
~~~

### 第一阶段会交付什么？

第一阶段聚焦对局模拟、地图、资源加载、操作反馈与画面。静态 GLB 场景可在正交 RTS 和第一人称观察视角之间切换。

在有 GPU 的原生环境中运行以下命令，打开 `artifacts/world/index.html` 切换查看两张静态渲染结果。

```sh
cargo run --locked -p rera21-render-wgpu --features preview --example world
```

### 对战平台如何切换红警2和尤里的复仇？

[经典 RTS 模块](crates/profiles/src/classic.rs)提供 `ra2` 和 `yuri` 两项配置。平台可先查询列表，再用 v2 的 profileId 按局选择。原有 v1 默认为 Yuri，返回格式不变。其他类型的游戏可以定义自己的启动选项和会话数据。独立启动接口可校验参数并运行合成探针，在线对局仍在开发。

```sh
cargo run --locked -p rera21-match -- --list-profiles
cargo run --locked -p rera21-match -- --launch examples/platform-ra2.json --check
cargo run --locked -p rera21-match -- --launch examples/platform-yuri.json --check
```

### 对战平台能跳过大厅直接启动吗？

**可以。** 独立构建目标 `rera21-match` 支持从文件或标准输入接收 [JSON 启动参数](examples/platform.json)。网页平台可以调用 [Wasm 适配器](sdk/web/rera21-match.mjs)。两种入口都无需加载内置大厅。

```sh
cargo run --locked -p rera21-match -- --launch examples/platform.json
```

示例会运行 1,024 帧合成测试，依次返回 `probe-started` 和 `probe-ended`。请求真实 `online` 对局时，目前会返回 `session_unavailable`，退出码为 3。

### 如何检查两次运行是否一致？

[`rera21-probe`](crates/probe/) 生成合成数据，检查脚本逐帧对比原生 Rust、Wasm 和独立 JavaScript 实现的输出。[`rera21-trace`](crates/trace/) 的 v1 格式每帧占 20 字节，依次记录逻辑帧号、状态指纹和事件指纹。比较同版本记录时，还要单独确认两次运行都达到了预期帧数或结束条件。
