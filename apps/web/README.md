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
Select your own MIX files and a local font. The files stay on your device.

After checks pass on a push to main, GitHub Actions publishes the tested
client using a short-lived identity scoped to the main workflow. The
[deployment record](https://main.rera21.org/version.json) identifies the
active commit. Reload to start a new session on the latest published build.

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

Open `http://127.0.0.1:8080/?game=ra2&start=battle` or use
`?game=yuri&start=menu`. Choose the MIX files from an installation you own
(including base files for Yuri) and a local font with the required glyphs.
For movies, include the optional movie archives or individual BIK files.
You can also select subtitle.txt and subtitlemd.txt for the respective modes.
The worker reads the files locally. Changing mode or reloading the page starts
a new session and requires a fresh selection.

The game has a fixed 4:3 canvas with browser-controlled fullscreen. Click
inside a live battle to lock and control the in-game cursor. Escape releases
the mouse and cancels an active tool or opens the battle menu. Safari may
consume the first Escape to dismiss its own banner. Switching tabs or
pausing releases capture. Click again in the battlefield to reacquire.
The toolbar lock preference, touch input and browsers without Pointer Lock
all support absolute input. Sound is opt-in.

The interactive worker decodes movies on demand with the same Rust decoder,
mixer and caption timing as the desktop client. Desktop playback uses a
separate decoding thread. Installers, MOD management, file-based saves and
external map management require the native executable. The [headless workers](../../sdk/web/README.md) provide a separate API.
