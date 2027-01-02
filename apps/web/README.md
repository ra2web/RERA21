# Interactive client

The native executable and the WebAssembly worker both build the
`rera21_engine_core` library in `crates/engine-core`. This keeps the existing
desktop package, launch commands and distribution scripts. The library owns
the game, menu, battlefield, picking, cursor geometry, rendering and mixer.
Platform adapters own the display surface, resource reads, system input and
audio device.

## Play the main branch

[Open the browser client](https://main.rera21.org/) or start a quick battle
with [Red Alert 2](https://main.rera21.org/?game=ra2&start=battle) or
[Yuri’s Revenge](https://main.rera21.org/?game=yuri&start=battle).
Select Chinese or English, then choose a game and a launch mode. Append
`?lang=en` or `?lang=zh` for a language-specific link. Text, maps, movies and
voices provided by the game files keep their original language.

Download a configured ZIP, enter a different HTTPS URL under **Download links**,
or import files you own. Remote archives must allow cross-origin reads. The
browser checks the size and SHA-256 of preset downloads. It can resume them
where private file storage is available. Local files stay on your device.

The first rendered frame triggers library storage. **Manage files** lets you
remove either version and clear unfinished downloads. Reloading reuses saved
files and preferences while the browser retains site data. Offline play also
requires the launcher and font to have finished caching.

After checks pass on a push to main, GitHub Actions publishes the tested
client using a short-lived identity scoped to the main workflow. The
[deployment record](https://main.rera21.org/version.json) identifies the
active commit. Reload to start a new session on the latest published build.

## Browser workers

The main site starts one engine worker when a game opens. On an isolated
page with shared memory and at least two logical cores it also starts up
to three helpers. They share simulation work and pixel composition. Small
simulation jobs stay on the engine worker. The simulation commits decisions
in a stable order, independently of frame timing.

In the console, call `window.rera21Workers()` during a battle. The result
includes the total lane count, helper count, shared memory flag and any
startup fallback reason. Compare two readings of `completedTasks` (simulation)
and `renderTasks` (composition) to see work completed on helpers. The result
is `null` outside a session. Use `?threads=1` to compare the serial path.

## Local browser build

Install the stable Rust target and the wasm-bindgen CLI version in Cargo.lock.
No web server or game data is embedded in this build.

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked --bin wasm-bindgen --version '=0.2.130' wasm-bindgen-cli
./tools/build-play.sh
node --test apps/web/*.test.mjs
python3 -m http.server 8080 --bind 127.0.0.1 --directory "${CARGO_TARGET_DIR:-target}/play"
```

For a dual build, use Node.js 24 and run the following in place of the
serial build command. Serve the resulting directory over HTTPS or localhost
with `Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp` on the document and worker
scripts. Allow same-origin module workers in the content security policy.
The simple Python server above exercises serial fallback.

```sh
export RERA21_NIGHTLY=nightly-2026-09-10
rustup toolchain install "$RERA21_NIGHTLY" --profile minimal --component rust-src
./tools/build-play.sh --threads
RERA21_CHECK_PLAY=1 ./tools/check.sh compare-parallel
```

Open `http://127.0.0.1:8080/?game=ra2&start=battle` or use
`?game=yuri&start=menu`. Choose the MIX files from an installation you own
(including base files for Yuri) and a local font with the required glyphs.
For movies, include the optional movie archives or individual BIK files.
You can also select subtitle.txt and subtitlemd.txt for the respective modes.
The worker reads the files locally. Changing mode or reloading the page starts
a new session. Local builds without a font catalog need a local font each time.

A host may serve `/launcher.json` separately from the client. It maps
`packs.ra2` and `packs.yuri` to `{url, bytes, sha256}` (HTTPS, integer, lowercase
hex), and `fonts.cjk` to `{path, name, integrity}` (same-origin file, filename,
SHA-256 subresource integrity value). Provide a `license` link for the fonts.
For versioned builds, serve the module service worker with
`Service-Worker-Allowed: /` and a matching document base URL.

The game uses a 4:3 canvas. Toggle fullscreen from the in-game main or
pause menu, or press Alt+Enter or F11. The browser owns fullscreen state.
On desktop the battlefield requests mouse capture automatically on entry
and resume. Escape releases capture and cancels an active tool or opens the
battle menu. Switching tabs and pausing also release capture. If the browser
requires a fresh gesture, a normal battlefield click retries the request.
Touch, pen and browsers without Pointer Lock retain absolute input.
Menus, loading screens and the pause panel use the system cursor. Only the
active battlefield draws a game cursor. Audio starts with the launch gesture
or the next permitted canvas interaction. Use the browser's tab or site
controls to mute playback. Exit from the in-game menu to return to the launcher.

The interactive worker decodes movies on demand with the same Rust decoder,
mixer and caption timing as the desktop client. Desktop playback uses a
separate decoding thread. Installers, MOD management, file-based saves and
external map management require the native executable. The [headless workers](../../sdk/web/README.md) provide a separate API.
