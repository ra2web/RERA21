import Foundation

// winit calls UIApplicationMain itself inside EventLoop::run_app, so this
// file intentionally uses top-level execution instead of @main / @UIApplicationMain.
let fileManager = FileManager.default
guard let documentsURL = fileManager.urls(for: .documentDirectory, in: .userDomainMask).first else {
    fatalError("RERA21: unable to resolve app Documents directory")
}

let dataURL = documentsURL.appendingPathComponent("RERA21", isDirectory: true)
let savesURL = dataURL.appendingPathComponent("saves", isDirectory: true)
for dirURL in [dataURL, savesURL] {
    do {
        try fileManager.createDirectory(at: dirURL, withIntermediateDirectories: true)
    } catch {
        NSLog("RERA21 warning: failed to create dir \(dirURL.path): \(error.localizedDescription)")
    }
}

/// Move `.sav` files created by earlier iOS builds directly under
/// `Documents/RERA21/{ra2,yuri}` (and `mods/<digest>/`) into the standard
/// `Documents/RERA21/saves/{ra2,yuri}` layout without overwriting existing files.
private func migrateLegacySavesIfNeeded(in dataURL: URL, to savesURL: URL) {
    let fm = FileManager.default

    func isDirectory(_ url: URL) -> Bool {
        var isDir: ObjCBool = false
        return fm.fileExists(atPath: url.path, isDirectory: &isDir) && isDir.boolValue
    }

    func moveSavFiles(from srcDir: URL, to dstDir: URL) {
        guard let entries = try? fm.contentsOfDirectory(
            at: srcDir,
            includingPropertiesForKeys: [.isRegularFileKey],
            options: []
        ) else {
            return
        }
        for item in entries where item.pathExtension.lowercased() == "sav" {
            guard (try? item.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true else {
                continue
            }
            let target = dstDir.appendingPathComponent(item.lastPathComponent, isDirectory: false)
            if fm.fileExists(atPath: target.path) {
                continue
            }
            do {
                try fm.createDirectory(at: dstDir, withIntermediateDirectories: true)
                try fm.moveItem(at: item, to: target)
                NSLog("RERA21: migrated legacy save \(item.lastPathComponent) to \(dstDir.path)")
            } catch {
                NSLog("RERA21 warning: failed to migrate save \(item.path): \(error.localizedDescription)")
            }
        }
    }

    func removeIfEmpty(_ url: URL) {
        guard isDirectory(url),
              let remaining = try? fm.contentsOfDirectory(atPath: url.path),
              remaining.isEmpty
        else {
            return
        }
        try? fm.removeItem(at: url)
    }

    for profile in ["ra2", "yuri"] {
        let legacyProfileURL = dataURL.appendingPathComponent(profile, isDirectory: true)
        guard isDirectory(legacyProfileURL) else {
            continue
        }
        let targetProfileURL = savesURL.appendingPathComponent(profile, isDirectory: true)
        moveSavFiles(from: legacyProfileURL, to: targetProfileURL)

        let legacyModsURL = legacyProfileURL.appendingPathComponent("mods", isDirectory: true)
        if isDirectory(legacyModsURL),
           let modDirs = try? fm.contentsOfDirectory(
               at: legacyModsURL,
               includingPropertiesForKeys: nil,
               options: []
           )
        {
            let targetModsURL = targetProfileURL.appendingPathComponent("mods", isDirectory: true)
            for modDir in modDirs where isDirectory(modDir) {
                let targetModDir = targetModsURL.appendingPathComponent(modDir.lastPathComponent, isDirectory: true)
                moveSavFiles(from: modDir, to: targetModDir)
                removeIfEmpty(modDir)
            }
            removeIfEmpty(legacyModsURL)
        }
        removeIfEmpty(legacyProfileURL)
    }
}

/// Rewrite any stale app-container UUIDs inside `game-data/sources.json` to
/// the current sandbox `Documents` path. iOS rotates the container UUID across
/// reinstalls and updates, which otherwise breaks stored `Source::Folder` paths.
private func relocateSandboxContainerPaths(in dataURL: URL, liveDocumentsPath: String) {
    let sourcesURL = dataURL.appendingPathComponent("game-data/sources.json")
    guard let raw = try? String(contentsOf: sourcesURL, encoding: .utf8) else {
        return
    }
    let pattern = #"(?:/private)?/[^"\\]+/Containers/Data/Application/[0-9A-Fa-f-]+/Documents"#
    guard let regex = try? NSRegularExpression(pattern: pattern) else {
        return
    }
    let range = NSRange(raw.startIndex..<raw.endIndex, in: raw)
    let template = NSRegularExpression.escapedTemplate(for: liveDocumentsPath)
    let updated = regex.stringByReplacingMatches(in: raw, range: range, withTemplate: template)
    guard updated != raw else {
        return
    }
    do {
        try updated.write(to: sourcesURL, atomically: true, encoding: .utf8)
        NSLog("RERA21: updated relocated sandbox paths in sources.json")
    } catch {
        NSLog("RERA21 warning: failed to update sources.json: \(error.localizedDescription)")
    }
}

setenv("RERA21_CONFIG_DIR", dataURL.path, 1)
setenv("RERA21_SAVE_DIR", savesURL.path, 1)
// Resolve the read-only bundle on every launch. Its installation path can
// change after an update, independently of the writable Documents container.
if let bundled = Bundle.main.resourceURL?.appendingPathComponent("GameData", isDirectory: true),
   (try? bundled.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true {
    setenv("RERA21_BUNDLED_ASSETS", bundled.path, 1)
}
NSLog("RERA21 sandbox data dir: \(dataURL.path), saves dir: \(savesURL.path)")

migrateLegacySavesIfNeeded(in: dataURL, to: savesURL)
relocateSandboxContainerPaths(in: dataURL, liveDocumentsPath: documentsURL.resolvingSymlinksInPath().path)
PlatformBridge.restoreSecurityScopedBookmarks()
FontResolver.configureEnvironment()
if ProcessInfo.processInfo.environment["RERA21_AUDIO"] != "silent" {
    AudioSessionManager.shared.configure()
}
IPadInputController.shared.detectInitialHardwareInput()

rera21_ios_main()
