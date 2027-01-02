# RERA21 on HarmonyOS NEXT

This experimental Stage app hosts the [interactive Web client](../web/README.md)
in ArkWeb. The Rust client runs as WebAssembly in a dedicated module worker.
It uses the Web client’s canvas, touch controls and gesture-activated audio. The demo has
no native graphics backend, bundled game files or separate gameplay code.

## Build

Use Node.js 22.18+ or 24.3+ with built-in TypeScript stripping, the Rust
Wasm target and the matching wasm-bindgen CLI from the Web build instructions.
Run these commands at the repository root.

```sh
node --test apps/harmonyos/origin.test.mjs
node apps/harmonyos/prepare.mjs
```

The second command runs `tools/build-play.sh` and copies the allowlisted files
from `${CARGO_TARGET_DIR:-target}/play` to the ignored
`entry/src/main/resources/rawfile/play/` directory. Rerun after changes.
To reuse an existing build from the same revision, pass `--stage-only`.

Open **apps/harmonyos** in DevEco Studio with HarmonyOS 6.0.0 (API 20).
Sync the project, set up debug signing locally, then run **entry** on a phone
or tablet. The minimum API level is 12. Keep credentials, signing profiles
and local project settings out of source control.

## Run and check

1. In airplane mode, choose Red Alert 2 or Yuri’s Revenge. Choose the menu
   or a quick battle **before** selecting files. Each navigation starts a
   fresh session.
2. Use the first system picker for the MIX files from your own installation
   (up to 500 files per selection). Include the base game files for Yuri.
   BIK movies and subtitle text files are optional. Use the second picker
   for one TTF, TTC, OTF or OTC font with the required glyphs.
3. Start the game and touch the battlefield to activate the touch controls.
   Try rotating between landscape orientations, leaving and resuming the app,
   cancelling the file picker and switching versions. Sound starts disabled.

## Offline boundary

The reserved origin `https://rera21.invalid/` is resolved by an in-process
[ArkWeb scheme handler](https://developer.huawei.com/consumer/en/doc/harmonyos-guides/web-scheme-handler).
Only the entry page and its four supported navigation links may open.
GET requests can read only the packaged files listed in `Origin.ts`. Module
scripts and Wasm receive explicit MIME types. No remote fallback, JavaScript
bridge, network permission or general storage permission is required by the
design. The system picker passes selected documents to the HTML file inputs.
Game files stay on the device. Touch preferences use Web storage.

The origin tests check routing and policy. Validate the signed HAP on a real
device before distribution, especially worker startup, Wasm loading, picker
URI access via FileReaderSync, and pause/resume. A desktop browser test
cannot establish those ArkWeb behaviors.
