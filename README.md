# RERA21 · Rust RTS engine for Red Alert 2 and Yuri’s Revenge

<img width="536" alt="RERA21 · Open-source real-time strategy engine" src="https://github.com/user-attachments/assets/c200bcb8-9281-4db8-915a-97fcc2419bee">

[![Join WannaFire on Discord](https://img.shields.io/badge/Discord-WannaFire-5865F2?logo=discord&logoColor=white)](https://discord.gg/FXsCHWu8x8) ![QQ Group 300804960](https://img.shields.io/badge/QQ%20Group-300804960-007ACC?logo=qq&logoColor=white)

**English** · [简体中文](README.zh-CN.md) · [Run on macOS](#run-on-macos) · [MIT license](LICENSE) · [Report an issue](https://github.com/ra2web/RERA21/issues/new) · [Submit a PR](https://github.com/ra2web/RERA21/compare)

**RERA21 is an independent, open-source real-time strategy (RTS) engine written in Rust by RA2WEB.** The engine code is MIT-licensed.

**Both Command & Conquer: Red Alert 2 and Yuri’s Revenge are playable in the native client.** Switch between the two modes for skirmishes or the complete Allied and Soviet campaigns. The client supports **all 38 campaign missions** (24 in Red Alert 2 and 14 in Yuri’s Revenge) and two training missions. We’re continuing to improve online multiplayer.

Both games now support **160-player offline skirmishes** on random maps. Play alongside or against up to **159 AI players**. In a separate stress test, the client displayed **20,000 units on screen at once**. We selected all 20,000 Conscripts in one drag and moved them with a single order.

<table>
  <tr>
    <th width="43%">Yuri’s Revenge · 160-seat skirmish lobby</th>
    <th width="57%">Red Alert 2 · 20,000 Conscripts on the move</th>
  </tr>
  <tr>
    <td><a href="https://github.com/user-attachments/assets/3bd5fd26-2f2b-40e5-b023-14515c9f0e2a"><img src="https://github.com/user-attachments/assets/3bd5fd26-2f2b-40e5-b023-14515c9f0e2a" alt="Full skirmish lobby with one human and 159 AI players in 20 teams"></a></td>
    <td><a href="https://github.com/user-attachments/assets/e8fa39a6-7e53-4d0b-9986-92a5f98a75a3"><img src="https://github.com/user-attachments/assets/e8fa39a6-7e53-4d0b-9986-92a5f98a75a3" alt="20,000 Conscripts converging on one destination after a single move order"></a></td>
  </tr>
</table>

Use game files you own or have permission to use. The WebAssembly (Wasm) adapter supports match setup and [serial or parallel battle simulation in Web Workers](sdk/web/README.md).

The native client and [web movie player](sdk/web/README.md#bink-movies) use [bik-rs](https://github.com/ra2web/bik-rs) to play Bink 1 video and audio. Keep the movie archives with your game files. No external decoder is required.

[中文简介](README.zh-CN.md) · 《红警2》和《尤里的复仇》双模式均已实现，两版的盟军、苏军战役共 38 关已全部支持。联机功能也在逐步完善中，欢迎您的体验～

## How to test tank movement in a clean-room exercise

**Why does a tank look airborne on a slope?** Try this black-box test. Keep the map, camera, heading and move order fixed. Give the implementer only the steps, screenshots and expected behavior. After each change, replay the order and compare when the tracks meet the slope and when the barrel levels out.

In the earlier build, the tank’s center rose while the hull stayed level. Now the [hull, turret and barrel share the terrain tilt](crates/engine-core/src/art/incline.rs). Across 34 slope samples, mean absolute RGB error in a 50 × 50 pixel crop around the tank fell from **33.74 to 23.28**. That measures local appearance. Checking motion also requires consecutive frames.

This clean-room exercise uses only inputs and visible results.

<details>
<summary>Compare three more cases · vehicle rocking, bridge repair and wall occlusion</summary>

- **Vehicle rocking.** Align both runs at the first movement. Watch the Battle Fortress lift its front tracks on contact, then check when they settle in the following frames.
- **Bridge repair.** A tank could drive across a visible gap. The [bridge deck and railings](crates/engine-core/src/decor/bridges.rs) now reappear when the engineer restores the crossing.
- **Wall occlusion.** Build a T-junction in front of the barracks. In a 22 × 12 pixel crop around the post cap, 210 pixels changed in the reference, 41 before the fix and 204 after it. We counted pixels where any RGB channel changed by more than 20 after placement. Move the wall behind the building to check the [reverse depth order](crates/engine-core/src/canvas/depth.rs).

</details>

<details>
<summary>Pixel measurements and a fixed-step capture command</summary>

We compared the same scene across a reference client and two RERA21 builds. We aligned the slope crops by up to one pixel horizontally and two vertically. We matched frames by map position and elevation, excluding two spawn points that shifted to neighboring cells. Frame numbers can differ between clients.

After [setting up the client](#run-on-macos), this example runs 120 steps with a fixed seed and saves a local screenshot. To reproduce a specific scene, also match the map, starting positions and input sequence.

~~~sh
mkdir -p artifacts
printf '0 fixed-step\n' > artifacts/capture.txt
./tools/desktop.sh --assets "/path/to/game" --profile yuri --direct --seed 42 \
  --offscreen --frames 120 --script artifacts/capture.txt --snapshot artifacts/frame.png
~~~

</details>

<details>
<summary>View two full-size screenshots from an earlier build</summary>

<a href="https://github.com/user-attachments/assets/5b7ddf0a-3bc6-4999-969a-2c8872b0358a"><img width="320" alt="RERA21 desktop development build 1" src="https://github.com/user-attachments/assets/5b7ddf0a-3bc6-4999-969a-2c8872b0358a"></a> <a href="https://github.com/user-attachments/assets/6f8796df-9aad-47c2-910a-3de8cc65be9d"><img width="320" alt="RERA21 desktop development build 2" src="https://github.com/user-attachments/assets/6f8796df-9aad-47c2-910a-3de8cc65be9d"></a>

</details>

## Run on macOS or Linux

Install [Rust with rustup](https://rustup.rs/). From the repository root, replace `/path/to/game` with the absolute path to your game data directory. The first run builds the native client.

~~~sh
cargo fetch --locked
./tools/desktop.sh --assets "/path/to/game" --profile yuri
~~~

On Linux, windowed launches default to native Wayland with Vulkan. Use a Wayland session with `WAYLAND_DISPLAY` (or `WAYLAND_SOCKET`) set. There is no automatic fallback: for an X11 or XWayland session, set `RERA21_WINDOW_BACKEND=x11` and make sure `DISPLAY` is set. This setting does not affect `--offscreen`.

Linux uses wgpu's adapter conformance check by default. For development with an experimental Vulkan driver that reports no conformance version, opt in with `WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER=1`.

| Game | Launch option | Required MIX archives |
| --- | --- | --- |
| Red Alert 2 | `--profile ra2` | `language.mix`, `ra2.mix`, `multi.mix` |
| Yuri’s Revenge | `--profile yuri` | `langmd.mix`, `ra2md.mix`, `multimd.mix` |

Run `./tools/desktop.sh` without a configured source to open setup. Choose **Find games on this computer** to search locally, or select or drop a game folder, MIX file or ZIP. You can add the base game and expansion in either order. Yuri’s Revenge needs **both** sets of files. Review the detected sources and choose the game to play. Folders stay in place. ZIPs are imported only when you confirm.

The optional, read-only search checks these locations in order.

1. Previously verified locations, Steam libraries including custom libraries, EA installation settings and Windows installation records.
2. Folders beside the launcher, common game locations such as Games, Westwood, Applications and Program Files, then Spotlight in your macOS home folder or Windows Search where available.
3. Desktop, Downloads, Documents and common extraction folders. The scan looks for unpacked files and does not open ZIP archives.

The search skips directory links and limits folder traversal to three levels with a separate budget for each personal folder. It can continue when an index is unavailable. Cancel any time. No search results are uploaded. When several copies are available, the guide prefers a complete installation and lets you change the selection.

**More options** opens the full setup screen, including storage and MOD management. **Local files** lets you choose a profile and link or copy a source. **Download from URL** accepts a direct HTTPS link to a ZIP. Use only files you are authorized to access. The ZIP, installed game data and optional movie packs each have a separate 1 GiB limit. Keep `movies01.mix` and `movies02.mix` for RA2 and `movmd03.mix` for Yuri. For larger sets, unpack and link the folder in place.

Campaign captions use `subtitle.txt` for RA2 and `subtitlemd.txt` for Yuri. Keep any loose subtitle files in the game folder. If a movie has no translation for the selected game, it plays without subtitles.

The client remembers the verified local source for offline play. It never saves the download URL. Open **遊戲資源** on the main menu or run with `--manage-assets` to switch sources, verify files or remove an import. Unlinking a folder leaves the original files in place. Imports are stored under `~/.config/rera21/game-data/packs` or `$RERA21_CONFIG_DIR/game-data/packs`.

Add `--direct` to start a skirmish without the lobby. You can also set `RERA21_ASSETS` instead of passing `--assets`. Keep the rest of your game installation available for maps, art and audio. See the [game profiles](crates/profiles/src/classic.rs) and [asset loader](crates/engine-core/src/library.rs).

The skirmish lobby remembers the confirmed map, mode, player and computer slots, speed, credits, unit count and game options across launches. Each game profile and mod has its own settings. Cancelling map selection keeps the previous map. Random choices stay random.

**Random maps and map management** are available in both profiles under Single Player → Skirmish → Select Map.

- **Random Map** generates a field for 2–160 seats. Choose inland, islands, a continent or a river valley. Adjust climate, water, relief, trees, ore, settlements and neutral technology buildings. Adding pedestrians and vehicles also enables settlements. Each starting area has two gold fields, each with an ore source at its center. Earlier map recipes keep their original layout. Press Random Map again to reroll, or click the seed field, type a decimal seed and press Enter. Use Map confirms the selection.
- **Save to Library** stores the generated field locally. **Export Map** writes a standalone `.map` file. Choose a new filename. Maps with more than eight starts or minerals outside the classic overlay grid require an extension-aware RERA21 client. Import them via Map Management to retain their full capacity.
- **Map Management** opens the local folder, scans a chosen directory recursively or lists maps from an HTTPS server or JSON manifest. Filter by name, import the selection, then confirm with Use Map. Copies are deduplicated by content. Removing a copy moves it to the library’s `Trash` and leaves the source intact. Choose trusted maps because they can include custom rules.

The library uses `maps/ra2` and `maps/yuri` inside the settings directory. Both games accept `.map`, `.mpr` and local `.mmx` packs. Yuri also accepts `.yrm`. A server root defaults to `maps/manifest.json`. Use direct same-origin paths relative to the manifest directory. Each map is limited to 8 MiB. Include `bytes` and `sha256` in each entry for verification when available.

```json
{"items":[{"path":"map/valley.map","title":"Valley","playerCount":4}]}
```

**Start a 160-player offline skirmish.** In either game profile, open Single Player → Skirmish → Select Map → Random Map, choose 160 seats and confirm. [View the Red Alert 2 lobby](https://github.com/user-attachments/assets/df975a44-d82d-459d-8c49-9022189b74cc). The generated map starts with 20 teams of eight. Existing maps keep their own capacity. Scroll through the roster or enter a seat number and press Enter. Select or lock seats before applying a batch edit, or undo the last batch. The first 30 colors are named. Other swatches show `#RRGGBB`.

Append `--map rmg-v3-160-13-0111000.rmg --seed 71 --direct` to the desktop command to reproduce an opening with map seed 13 and match seed 71.

**Play on a LAN.** Use the same desktop build, game profile, map and mod. Choose Multiplayer → LAN Game → Create Game. Guests can double-click the room or choose Direct IP and enter the host’s IPv4 or IPv6 address, such as `192.168.1.10` or `[fd00::10]:32121`.

Use a trusted LAN where all players can reach one another. The initial host uses port 32121 for gameplay (TCP) and discovery (UDP). Each guest listens on a temporary TCP port for host transfers. A password controls admission. Game traffic is unencrypted.

The host counts toward the **12 human players**. For 12 players against 148 computer opponents, select a 160-seat random map and click Co-op vs AI. Players join team 1 and computers fill team 2. Guests must ready up again after settings change.

**In battle**, click **LAN Stats +** at the top right to see the host, turn window and each player’s round-trip time, lag in ticks and transfer rates. The host can select **Transfer host → Confirm & stay** to keep playing as a guest. If the host disconnects, recovery starts automatically. Both paths select the next connected player in seat order.

For three or more players, recovery requires a majority of the last agreed human roster. If only two players remain and their connection breaks, the host yields to the guest. Recovery stops if the remaining clients cannot reconnect or disagree on orders or battle state.

Loading a saved game leaves your usual lobby settings intact. Launching with `--map` or `--campaign` keeps lobby edits for that session only. An explicit `--speed` takes precedence over the saved speed, even after importing game files.

During a battle, move the pointer to an edge or corner to scroll. On macOS the game captures the pointer inside the game area. Hold Command to release it temporarily, or press Command+G to toggle capture. Opening the pause menu or switching apps also releases it.

### Optional download catalog

Distributors can configure **Get game files** with build environment variables or the equivalent repository variables in the Desktop packages workflow. Leave them unset for the local setup guide with **How to get files**. Opening setup, scanning, or launching a saved game never requests the catalog.

| Build variable | Value |
| --- | --- |
| `RERA21_RESOURCE_CATALOG_URL` | Direct HTTPS URL of the signed catalog |
| `RERA21_RESOURCE_PUBLIC_KEY` | Standard Base64 of the 32-byte Ed25519 public key |
| `RERA21_RESOURCE_CHANNEL` | Optional channel, default `stable`. Use 1–64 ASCII letters, digits, dots, underscores or hyphens. |

These values are visible in the client. Keep the private signing key offline and never include credentials. Only list files you have permission to distribute. To change mirrors, publish a new signed catalog at the same location. Changing the catalog URL or trust key requires a new build.

The HTTPS response is JSON up to 64 KiB with two fields, `payload` (standard Base64 of the exact UTF-8 JSON bytes) and `signature` (standard Base64 of the Ed25519 signature over those **decoded bytes**). The payload contains `version` (integer `1`), `channel`, `expires` (Unix seconds, UTC), and one or both of `ra2` and `yuri`. Each game entry contains the following fields.

| Field | Meaning |
| --- | --- |
| `name` | Display name of at most 80 characters |
| `bytes` | Exact ZIP length, from 1 byte to 1 GiB |
| `sha256` | 64 hexadecimal digits for that ZIP |
| `mirrors` | 1–8 direct HTTPS URLs for identical bytes, tried in order |

The optional boolean `includes_ra2` defaults to `false`. Set it to `true` only on a `yuri` entry whose ZIP contains both games. In a fresh setup the client downloads that ZIP once and registers both games. A selected local base takes precedence over the bundled base. Separate expansion archives still require a local or downloadable base. The client verifies the signature, channel and expiration before presenting options. Players can use the prefilled link, type or paste their own direct HTTPS ZIP link, or restore the default. Downloads start only after confirmation and reject redirects. For catalog mirrors, the client verifies the signed length and SHA-256 before import. Custom links are labeled separately and checked for size limits and compatible game files. Only use sources you trust. The manual URL importer is also available without a catalog.

Run `python3 tools/test-resource-catalog.py` with Node.js and OpenSSL for a working loopback example using temporary keys and synthetic archives.

## Can I build a commercial RTS with RERA21?

**Yes.** The [MIT License](LICENSE) lets you build open-source or proprietary games and integrate the engine into a commercial platform. Keep the copyright and permission notices in copies or substantial portions of the engine. You choose whether to publish your own source code.

The game files are supplied separately. The screenshots illustrate behavior during testing. Third-party code and game content retain their own terms.

## Tested battle sizes and future targets

| Workload | Supported today | What we tested |
| --- | --- | --- |
| Offline skirmish | **160 players** including one human and 159 AI players | We filled 20 teams of eight and started a match on a random map. |
| Units on screen | **20,000 units** | On a separate test map, the client drew all 20,000 Conscripts in each of 502 consecutive frames at 3840 × 2160 and 50% zoom. All units received the same move order after a single drag selection. |

We’re still testing the following targets.

| Workload | Target | How we’ll test it |
| --- | --- | --- |
| Large maps | Up to **1,000 × 1,000 cells** (one million cells) | Track memory use, pathfinding time, and frame-time spikes while moving groups and scrolling across the map. |
| Online multiplayer | Stable matches with **around 30 human players** | Run full matches on separate clients, introduce delay and packet loss, and check for stalls, desyncs, and inconsistent results. |

### How will the engine keep matches smooth and synchronized?

The planned architecture gives one Rust simulation control of the match. Rendering and audio read snapshots. Pathfinding and AI can compute in parallel, then the simulation applies their decisions in a fixed order. A slower display or a different number of worker threads should leave the outcome unchanged.

Our goal is to replay the same commands on native and Wasm builds and compare each tick. If two runs end with the same score but disagree halfway through, the [trace comparator](crates/trace/src/lib.rs) can pinpoint the first divergent frame.

## Can I use AI to contribute?

**Yes. We actively encourage AI-assisted development and pull requests, including draft PRs.** Use your preferred coding agent to investigate a bug, write a failing test, improve documentation, or implement a feature.

Stuck halfway through? [Open a draft PR](https://github.com/ra2web/RERA21/compare) with what you tried, what you expected, and where it broke. **The maintainers will take responsibility for resolving blockers**, including integration issues and failing checks. A small reproducible example is enough to get started.

## Every contribution gets credit

We credit **everyone who contributes**, including people who share the project, make videos, write tutorials, submit PRs, report bugs, provide useful references in issues, test builds, or translate documentation.

Tell us the name or handle you want us to use in the PR or issue. If your contribution happened elsewhere, [send us a link or a short description](https://github.com/ra2web/RERA21/issues/new?title=Contributor%20credit). We’ll include your name and what you contributed in the project credits. You can also choose to remain anonymous.

## Developer tools and platform integration

The [official hosts and SDK examples](sdk/README.md) cover desktop, iOS, Android, HarmonyOS NEXT and Web. They share one touch design. Android and HarmonyOS are experimental. Please maintain alternative controls in separate repositories. Proposals for new shared APIs are welcome through issues and pull requests.

### Which build am I running?

Development builds show the first eight characters of the Git commit in the main menu and in `rera21-desktop --version`. This includes local `cargo build --release` and manual Actions runs. Without Git metadata the menu leaves the label blank.

Merge release changes and `tools/release/NOTES.md` into `main` by pull request. Once **Repository checks** passes for that push, tag the verified commit with `vX.Y.Z` and push the tag. The **Desktop packages** workflow checks that the commit is on `main` and has passed those checks before packaging. No separate release branch or Cargo version bump is required. Official releases require the [catalog URL and public key](#optional-download-catalog) and recheck the tag before publication.

The workflow injects the pushed tag as `RERA21_RELEASE_VERSION`. Both games, the CLI, archive names and release notes use that tag. To test locally, set the variable for both the Cargo build and the packaging command. Changing it at launch has no effect. Run `python3 -B tools/release/test_release.py` to check version labels, release eligibility and archive manifests without publishing.

### Who handles client updates?

**Visit Website** opens [rera21.org](https://rera21.org/). When a standalone desktop release reaches the main menu, it checks [latest.json](https://rera21.org/latest.json) in the background. The website generates this feed from the same stable release as the download page. The `version` field is a three-part number such as `0.0.10`. A newer version adds **Get Update** to the menu. It opens the [official download page](https://rera21.org/download/) only when clicked. The client never installs files or follows links supplied by the feed.

To let a match platform manage updates, pass `--external-updates` to the desktop process or set `RERA21_EXTERNAL_UPDATES=1` in its environment. Both disable the request and notice for that session, including after switching games. The website button stays available.

Checks run only at the main menu. If the client is current it checks again after 24 hours. Failed checks retry after one hour. These timers and detected offers last until exit. Development builds, direct matches, scripted runs, Web and mobile hosts skip this check.

### How do I check Rust changes quickly?

The first command scans Rust source without building. It returns a nonzero status on patterns that need review, including long numeric literals. The second command runs Clippy and may compile dependencies. The full suite in `./tools/check.sh` also requires Node.js 22 or newer. On Linux, building the desktop client requires `libasound2-dev` and `pkg-config`, and one of its tests needs a Chinese font. Install `fonts-wqy-microhei` or `fonts-noto-cjk`, or set `RERA21_FONT` to the path of a Chinese font file. The client does not search for other installed fonts. To run part of the suite, pass stage names, for example `./tools/check.sh test compare-match`.

~~~sh
./tools/check-desktop.sh --source-only
cargo clippy --locked --offline --release --no-deps --all-targets -j1 -p rera21-sim -p rera21-match -p rera21-desktop -p rera21-engine-core -p rera21-client -- -D warnings
~~~

### What does the first phase cover?

Phase one focuses on simulation, maps, assets, controls and battlefield rendering. The static GLB preview switches between an orthographic RTS camera and a first-person observer.

Run this command on a native machine with a GPU and open `artifacts/world/index.html` to switch between the two captured frames.

```sh
cargo run --locked -p rera21-render-wgpu --features preview --example world
```

### How does a platform select Red Alert 2 or Yuri’s Revenge?

The [classic RTS module](crates/profiles/src/classic.rs) defines `ra2` and `yuri` as separate profiles. A platform can discover profiles and select one per match using the v2 launch protocol. The v1 request keeps its existing event format and defaults to Yuri. Other game types can supply their own options and session data. The standalone launch interface validates requests and runs a synthetic probe. Online sessions are in development.

```sh
cargo run --locked -p rera21-match -- --list-profiles
cargo run --locked -p rera21-match -- --launch examples/platform-ra2.json --check
cargo run --locked -p rera21-match -- --launch examples/platform-yuri.json --check
```

### Can a multiplayer platform launch the engine without a lobby?

**Yes.** The standalone `rera21-match` target accepts a [JSON launch request](examples/platform.json) from a file or standard input. Web hosts can use the [Wasm adapter](sdk/web/rera21-match.mjs). Both entry points bypass the built-in lobby.

```sh
cargo run --locked -p rera21-match -- --launch examples/platform.json
```

The example runs a 1,024-frame synthetic probe and returns `probe-started` and `probe-ended`. A real `online` request currently returns `session_unavailable` with exit code 3.

### How do I compare two runs?

[`rera21-probe`](crates/probe/) generates synthetic data. The checks compare native Rust and Wasm output against an independent JavaScript implementation, frame by frame. The [`rera21-trace`](crates/trace/) v1 format uses 20 bytes per frame for the tick number, state fingerprint, and event fingerprint. When comparing traces from the same build, also verify that each run reached its expected duration or end condition.
