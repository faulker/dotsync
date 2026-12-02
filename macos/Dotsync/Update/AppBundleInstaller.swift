import AppKit
import CryptoKit
import Foundation
import Security

/// Installs a release over the running app: download, check the SHA-256 against the
/// release's checksums file, unzip, check bundle id, version and code signature, then
/// hand off to a small shell script that swaps the bundle once the app quits and reopens it.
struct AppBundleInstaller: UpdateInstalling {
    var session: URLSession = .shared
    /// The bundle being replaced. The running app outside tests.
    var appURL: URL = Bundle.main.bundleURL

    /// Downloads, verifies and swaps in `release`, then quits so the script can relaunch.
    func install(_ release: Release) async throws {
        try Self.checkReplaceable(appURL)
        let fm = FileManager.default
        let work = fm.temporaryDirectory.appendingPathComponent("dotsync-update-\(UUID().uuidString)")
        try fm.createDirectory(at: work, withIntermediateDirectories: true)

        do {
            let zip = work.appendingPathComponent(release.appAssetName)
            try await download(release.appAssetURL, to: zip)
            let sumsFile = work.appendingPathComponent("checksums-sha256.txt")
            try await download(release.checksumsURL, to: sumsFile)
            let sums = try String(contentsOf: sumsFile, encoding: .utf8)
            try Self.verifyChecksum(of: zip, named: release.appAssetName, checksums: sums)

            let extracted = work.appendingPathComponent("extracted")
            try Self.run("/usr/bin/ditto", ["-x", "-k", zip.path, extracted.path], orThrow: .extractFailed)
            guard let newApp = try fm.contentsOfDirectory(at: extracted, includingPropertiesForKeys: nil)
                .first(where: { $0.pathExtension == "app" }) else {
                throw UpdateError.badBundle("no .app in the zip.")
            }
            let current = Bundle(url: appURL)
            try Self.verifyBundle(newApp, version: release.version, bundleId: current?.bundleIdentifier)
            try Self.verifySignature(of: newApp, matching: appURL)

            try relaunch(newApp: newApp, work: work)
        } catch {
            try? fm.removeItem(at: work)
            throw error
        }
        await MainActor.run { NSApp.terminate(nil) }
    }

    /// Refuses locations the app can't be swapped in: read-only folders and
    /// Gatekeeper's randomized (translocated) copies.
    static func checkReplaceable(_ appURL: URL) throws {
        if appURL.path.contains("/AppTranslocation/") {
            throw UpdateError.notReplaceable("Move Dotsync to your Applications folder to enable updates.")
        }
        let parent = appURL.deletingLastPathComponent().path
        guard FileManager.default.isWritableFile(atPath: parent) else {
            throw UpdateError.notReplaceable("Dotsync can't write to \(parent), so it can't update itself.")
        }
    }

    /// Checks the SHA-256 of `file` against its line in a `shasum -a 256` output.
    static func verifyChecksum(of file: URL, named name: String, checksums: String) throws {
        let expected = checksums
            .split(whereSeparator: \.isNewline)
            .compactMap { line -> String? in
                let parts = line.split(separator: " ", omittingEmptySubsequences: true)
                guard parts.count >= 2 else { return nil }
                // shasum marks binary mode with a leading "*" on the file name.
                let fileName = parts[1].hasPrefix("*") ? String(parts[1].dropFirst()) : String(parts[1])
                return fileName == name ? String(parts[0]).lowercased() : nil
            }
            .first
        guard let expected else { throw UpdateError.checksumMissing(name) }
        let data = try Data(contentsOf: file, options: .mappedIfSafe)
        let actual = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        guard actual == expected else { throw UpdateError.checksumMismatch }
    }

    /// Checks that the new bundle has the expected version and the running app's bundle id.
    static func verifyBundle(_ app: URL, version: String, bundleId: String?) throws {
        guard let bundle = Bundle(url: app) else { throw UpdateError.badBundle("not an app bundle.") }
        let shortVersion = bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String
        guard shortVersion == version else {
            throw UpdateError.badBundle("version \(shortVersion ?? "none"), expected \(version).")
        }
        if let bundleId, bundle.bundleIdentifier != bundleId {
            throw UpdateError.badBundle("bundle id \(bundle.bundleIdentifier ?? "none").")
        }
    }

    /// Checks the new app's signature is intact and, when the running app is signed by a
    /// team (Developer ID), that the new one is signed by the same team.
    static func verifySignature(of newApp: URL, matching currentApp: URL) throws {
        let newCode = try staticCode(newApp)
        let flags = SecCSFlags(rawValue: kSecCSCheckAllArchitectures | kSecCSStrictValidate | kSecCSCheckNestedCode)
        let status = SecStaticCodeCheckValidity(newCode, flags, nil)
        guard status == errSecSuccess else {
            throw UpdateError.badSignature(SecCopyErrorMessageString(status, nil) as String? ?? "status \(status)")
        }
        guard let currentTeam = try? teamId(staticCode(currentApp)) else { return }
        let newTeam = try? teamId(newCode)
        guard newTeam == currentTeam else {
            throw UpdateError.badSignature("signed by \(newTeam ?? "no team"), expected \(currentTeam).")
        }
    }

    /// Static code object for a bundle on disk.
    private static func staticCode(_ url: URL) throws -> SecStaticCode {
        var code: SecStaticCode?
        let status = SecStaticCodeCreateWithPath(url as CFURL, [], &code)
        guard status == errSecSuccess, let code else {
            throw UpdateError.badSignature("can't read signature (status \(status)).")
        }
        return code
    }

    /// Team identifier from a signature, or nil when ad-hoc signed.
    private static func teamId(_ code: SecStaticCode) -> String? {
        var info: CFDictionary?
        guard SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let dict = info as? [String: Any] else { return nil }
        return dict[kSecCodeInfoTeamIdentifier as String] as? String
    }

    /// Downloads `url` to `dest`, failing on any non-200 response.
    private func download(_ url: URL, to dest: URL) async throws {
        let (temp, response) = try await session.download(from: url)
        let code = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard code == 200 else { throw UpdateError.badResponse(code) }
        try FileManager.default.moveItem(at: temp, to: dest)
    }

    /// Starts a detached script that waits for this process to exit, swaps the bundle
    /// (restoring the old one if the move fails) and reopens the app.
    private func relaunch(newApp: URL, work: URL) throws {
        let script = """
        PID="$1"; NEW="$2"; DEST="$3"; WORK="$4"
        while kill -0 "$PID" 2>/dev/null; do sleep 0.2; done
        if mv "$DEST" "$WORK/previous.app"; then
          if mv "$NEW" "$DEST"; then
            rm -rf "$WORK"
          else
            mv "$WORK/previous.app" "$DEST"
          fi
        fi
        open "$DEST"
        """
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/sh")
        process.arguments = ["-c", script, "dotsync-update",
                             String(ProcessInfo.processInfo.processIdentifier),
                             newApp.path, appURL.path, work.path]
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
    }

    /// Runs a tool to completion, throwing `error` on a non-zero exit.
    private static func run(_ tool: String, _ args: [String], orThrow error: UpdateError) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = args
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else { throw error }
    }
}
