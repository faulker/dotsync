import CryptoKit
import XCTest
@testable import Dotsync

/// Release source that returns a fixed result and counts calls.
private final class MockReleaseSource: ReleaseSource {
    var result: Result<Release, Error>
    private(set) var calls = 0

    init(_ result: Result<Release, Error>) { self.result = result }

    /// Returns the canned result.
    func latest() async throws -> Release {
        calls += 1
        return try result.get()
    }
}

/// Installer that records what it was asked to install.
private final class MockInstaller: UpdateInstalling {
    var error: Error?
    private(set) var installed: [Release] = []

    /// Records the release, then throws `error` if set.
    func install(_ release: Release) async throws {
        installed.append(release)
        if let error { throw error }
    }
}

/// Prompter that returns a fixed answer and records what it was asked about.
private final class MockPrompter: UpdatePrompting {
    var answer: UpdateChoice
    private(set) var asked: [Release] = []

    init(_ answer: UpdateChoice = .later) { self.answer = answer }

    /// Records the release and returns the canned answer.
    @MainActor func ask(_ release: Release, currentVersion: String) async -> UpdateChoice {
        asked.append(release)
        return answer
    }
}

/// Tests for version comparison, release parsing, checksum checks and the updater's state.
@MainActor
final class UpdaterTests: XCTestCase {
    private var defaults: UserDefaults!
    private let suite = "UpdaterTests"

    override func setUp() {
        super.setUp()
        UserDefaults().removePersistentDomain(forName: suite)
        defaults = UserDefaults(suiteName: suite)
    }

    override func tearDown() {
        UserDefaults().removePersistentDomain(forName: suite)
        super.tearDown()
    }

    /// A release with the given tag.
    private func release(_ tag: String) -> Release {
        Release(tag: tag, version: String(tag.dropFirst()),
                appAssetName: "Dotsync-\(tag)-macos.zip",
                appAssetURL: URL(string: "https://example.com/app.zip")!,
                checksumsURL: URL(string: "https://example.com/sums.txt")!,
                pageURL: nil)
    }

    /// An updater on the test defaults, running version 1.0.0.
    private func updater(_ source: MockReleaseSource, _ installer: MockInstaller,
                         prompter: MockPrompter = MockPrompter(),
                         now: @escaping () -> Date = Date.init) -> Updater {
        Updater(source: source, installer: installer, prompter: prompter, defaults: defaults, currentVersion: "1.0.0", now: now)
    }

    // MARK: AppVersion

    /// Numeric comparison, not string comparison, with prefixes and suffixes ignored.
    func testVersionComparison() {
        XCTAssertTrue(AppVersion.isNewer("v1.0.1", than: "1.0.0"))
        XCTAssertTrue(AppVersion.isNewer("1.10.0", than: "1.9.9"))
        XCTAssertTrue(AppVersion.isNewer("2", than: "1.9"))
        XCTAssertFalse(AppVersion.isNewer("1.0", than: "1.0.0"))
        XCTAssertFalse(AppVersion.isNewer("v1.0.0", than: "1.0.0"))
        XCTAssertFalse(AppVersion.isNewer("0.9.9", than: "1.0.0"))
        XCTAssertEqual(AppVersion.components("v1.2.3-beta+5"), [1, 2, 3])
    }

    // MARK: GitHubReleaseSource.parse

    /// Picks the app zip and checksums out of the asset list.
    func testParseRelease() throws {
        let json = """
        {"tag_name":"v1.2.3","html_url":"https://github.com/faulker/dotsync/releases/tag/v1.2.3",
         "assets":[
          {"name":"dotsync-v1.2.3-aarch64-apple-darwin.tar.gz","browser_download_url":"https://x/cli.tar.gz"},
          {"name":"Dotsync-v1.2.3-macos.zip","browser_download_url":"https://x/app.zip"},
          {"name":"checksums-sha256.txt","browser_download_url":"https://x/sums.txt"}]}
        """
        let r = try GitHubReleaseSource.parse(Data(json.utf8))
        XCTAssertEqual(r.tag, "v1.2.3")
        XCTAssertEqual(r.version, "1.2.3")
        XCTAssertEqual(r.appAssetName, "Dotsync-v1.2.3-macos.zip")
        XCTAssertEqual(r.appAssetURL.absoluteString, "https://x/app.zip")
        XCTAssertEqual(r.checksumsURL.absoluteString, "https://x/sums.txt")
    }

    /// A release without the app zip is rejected.
    func testParseReleaseWithoutAppFails() {
        let json = #"{"tag_name":"v1.2.3","assets":[{"name":"checksums-sha256.txt","browser_download_url":"https://x/s"}]}"#
        XCTAssertThrowsError(try GitHubReleaseSource.parse(Data(json.utf8))) { error in
            XCTAssertEqual(error as? UpdateError, .missingAsset("macOS app zip"))
        }
    }

    // MARK: Checksums

    /// Matches the file's line in shasum output and rejects a wrong hash or missing entry.
    func testVerifyChecksum() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let file = dir.appendingPathComponent("a.zip")
        let data = Data("hello".utf8)
        try data.write(to: file)
        let hash = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()

        let good = "deadbeef  other.zip\n\(hash)  a.zip\n"
        XCTAssertNoThrow(try AppBundleInstaller.verifyChecksum(of: file, named: "a.zip", checksums: good))
        XCTAssertNoThrow(try AppBundleInstaller.verifyChecksum(of: file, named: "a.zip", checksums: "\(hash) *a.zip"))
        XCTAssertThrowsError(try AppBundleInstaller.verifyChecksum(of: file, named: "a.zip", checksums: "00  a.zip")) {
            XCTAssertEqual($0 as? UpdateError, .checksumMismatch)
        }
        XCTAssertThrowsError(try AppBundleInstaller.verifyChecksum(of: file, named: "a.zip", checksums: "\(hash)  b.zip")) {
            XCTAssertEqual($0 as? UpdateError, .checksumMissing("a.zip"))
        }
    }

    /// Translocated copies can't be updated in place.
    func testTranslocatedAppIsNotReplaceable() {
        let url = URL(fileURLWithPath: "/private/var/folders/x/AppTranslocation/ABC/d/Dotsync.app")
        XCTAssertThrowsError(try AppBundleInstaller.checkReplaceable(url))
    }

    // MARK: Updater

    /// Automatic checks default to on and the version comes from init.
    func testDefaults() {
        let u = updater(MockReleaseSource(.success(release("v1.0.0"))), MockInstaller())
        XCTAssertTrue(u.autoUpdate)
        XCTAssertEqual(u.currentVersion, "1.0.0")
        XCTAssertNil(u.lastCheck)
        XCTAssertTrue(u.isDue)
    }

    /// Same version: up to date, nothing installed, last check recorded.
    func testCheckNowUpToDate() async {
        let installer = MockInstaller()
        let u = updater(MockReleaseSource(.success(release("v1.0.0"))), installer)
        await u.checkNow()
        XCTAssertEqual(u.phase, .upToDate)
        XCTAssertTrue(installer.installed.isEmpty)
        XCTAssertNotNil(u.lastCheck)
        XCTAssertNotNil(defaults.object(forKey: Updater.lastCheckKey))
    }

    /// Check now never installs or asks: it reports, and Install installs.
    func testCheckNowOnlyReports() async {
        let installer = MockInstaller()
        let prompter = MockPrompter(.install)
        let u = updater(MockReleaseSource(.success(release("v1.1.0"))), installer, prompter: prompter)
        await u.checkNow()
        XCTAssertEqual(u.phase, .available(release("v1.1.0")))
        XCTAssertTrue(installer.installed.isEmpty)
        XCTAssertTrue(prompter.asked.isEmpty)
        await u.installAvailable()
        XCTAssertEqual(installer.installed, [release("v1.1.0")])
    }

    /// An automatic check asks first; "Update now" installs.
    func testAutomaticCheckAsksThenInstalls() async {
        let installer = MockInstaller()
        let prompter = MockPrompter(.install)
        let u = updater(MockReleaseSource(.success(release("v1.1.0"))), installer, prompter: prompter)
        await u.launchCheck()
        XCTAssertEqual(prompter.asked, [release("v1.1.0")])
        XCTAssertEqual(installer.installed, [release("v1.1.0")])
    }

    /// "Later" installs nothing and leaves the release available.
    func testLaterInstallsNothing() async {
        let installer = MockInstaller()
        let prompter = MockPrompter(.later)
        let u = updater(MockReleaseSource(.success(release("v1.1.0"))), installer, prompter: prompter)
        await u.launchCheck()
        XCTAssertEqual(prompter.asked.count, 1)
        XCTAssertTrue(installer.installed.isEmpty)
        XCTAssertEqual(u.phase, .available(release("v1.1.0")))
    }

    /// "Skip this version" stops automatic checks asking about it (and is
    /// remembered), but a newer release asks again.
    func testSkipThisVersion() async {
        var clock = Date(timeIntervalSince1970: 1_000_000)
        let source = MockReleaseSource(.success(release("v1.1.0")))
        let prompter = MockPrompter(.skip)
        let u = updater(source, MockInstaller(), prompter: prompter, now: { clock })
        await u.launchCheck()
        XCTAssertEqual(u.skippedVersion, "1.1.0")
        XCTAssertEqual(defaults.string(forKey: Updater.skippedVersionKey), "1.1.0")
        clock += Updater.checkInterval
        await u.scheduledCheck()
        XCTAssertEqual(prompter.asked.count, 1)
        XCTAssertEqual(u.phase, .available(release("v1.1.0")))

        source.result = .success(release("v1.2.0"))
        clock += Updater.checkInterval
        await u.scheduledCheck()
        XCTAssertEqual(prompter.asked.last, release("v1.2.0"))
    }

    /// Launch and scheduled checks don't run when auto-update is off.
    func testAutomaticChecksSkippedWhenDisabled() async {
        defaults.set(false, forKey: Updater.autoUpdateKey)
        let source = MockReleaseSource(.success(release("v1.1.0")))
        let u = updater(source, MockInstaller())
        await u.launchCheck()
        await u.scheduledCheck()
        XCTAssertEqual(source.calls, 0)
        XCTAssertEqual(u.phase, .idle)
    }

    /// The scheduled check runs only once a day has passed since the last one.
    func testScheduledCheckWaitsADay() async {
        var clock = Date(timeIntervalSince1970: 1_000_000)
        let source = MockReleaseSource(.success(release("v1.0.0")))
        let u = updater(source, MockInstaller(), now: { clock })
        await u.launchCheck()
        XCTAssertEqual(source.calls, 1)
        clock += 60 * 60
        await u.scheduledCheck()
        XCTAssertEqual(source.calls, 1)
        clock += Updater.checkInterval
        await u.scheduledCheck()
        XCTAssertEqual(source.calls, 2)
    }

    /// Failures from the source or installer land in `.failed`.
    func testFailuresAreReported() async {
        let source = MockReleaseSource(.failure(UpdateError.badResponse(500)))
        let installer = MockInstaller()
        let u = updater(source, installer, prompter: MockPrompter(.install))
        await u.checkNow()
        XCTAssertEqual(u.phase, .failed("GitHub returned HTTP 500."))

        source.result = .success(release("v2.0.0"))
        installer.error = UpdateError.checksumMismatch
        await u.launchCheck()
        XCTAssertEqual(u.phase, .failed(UpdateError.checksumMismatch.errorDescription!))
    }

    /// The toggle persists to defaults.
    func testSetAutoUpdatePersists() {
        let u = updater(MockReleaseSource(.success(release("v1.0.0"))), MockInstaller())
        u.setAutoUpdate(false)
        XCTAssertFalse(u.autoUpdate)
        XCTAssertEqual(defaults.object(forKey: Updater.autoUpdateKey) as? Bool, false)
    }
}
