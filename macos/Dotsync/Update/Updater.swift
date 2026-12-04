import AppKit
import Foundation

/// A published GitHub release that carries a macOS app build.
struct Release: Equatable {
    /// Git tag, e.g. "v1.2.3".
    let tag: String
    /// Tag without the leading "v", e.g. "1.2.3".
    let version: String
    /// File name of the app zip, as listed in the checksums file.
    let appAssetName: String
    /// Download URL of the app zip.
    let appAssetURL: URL
    /// Download URL of checksums-sha256.txt.
    let checksumsURL: URL
    /// Release page on GitHub.
    let pageURL: URL?
}

/// Where the updater learns about the newest release. Swapped for a mock in tests.
protocol ReleaseSource {
    /// Fetches the newest published (non-draft, non-prerelease) release.
    func latest() async throws -> Release
}

/// Downloads, verifies and installs a release. On success the app relaunches,
/// so a returning call means the install did not happen.
protocol UpdateInstalling {
    /// Installs `release` over the running app and relaunches it.
    func install(_ release: Release) async throws
}

/// What the user picked when asked about a new release.
enum UpdateChoice: Equatable {
    /// Download and install it now.
    case install
    /// Ask again at the next automatic check.
    case later
    /// Never ask about this version again (Check now still finds it).
    case skip
}

/// Asks the user whether to install a release. Swapped for a mock in tests.
protocol UpdatePrompting {
    /// Shows the question and returns the answer.
    @MainActor func ask(_ release: Release, currentVersion: String) async -> UpdateChoice
}

/// Dotted numeric versions ("v1.2.3", "1.2"), compared component by component.
enum AppVersion {
    /// Numeric components of `text`. A leading "v" and any "-pre" or "+build" suffix are ignored.
    static func components(_ text: String) -> [Int] {
        var core = text.trimmingCharacters(in: .whitespaces)
        if core.hasPrefix("v") || core.hasPrefix("V") { core.removeFirst() }
        if let cut = core.firstIndex(where: { $0 == "-" || $0 == "+" }) { core = String(core[..<cut]) }
        return core.split(separator: ".").map { Int($0) ?? 0 }
    }

    /// True when `candidate` is a higher version than `current`. Missing components count as 0.
    static func isNewer(_ candidate: String, than current: String) -> Bool {
        let a = components(candidate)
        let b = components(current)
        for i in 0..<max(a.count, b.count) {
            let x = i < a.count ? a[i] : 0
            let y = i < b.count ? b[i] : 0
            if x != y { return x > y }
        }
        return false
    }
}

/// Checks GitHub for new releases on launch, once a day and on demand. When an
/// automatic check finds one, it asks the user (Update now, Later, Skip this
/// version) instead of installing on its own. State is published for the
/// Settings "Updates" section.
@MainActor
final class Updater: ObservableObject {
    /// What the updater is doing, or what the last check found.
    enum Phase: Equatable {
        case idle
        case checking
        case upToDate
        case available(Release)
        case installing(Release)
        case failed(String)
    }

    /// UserDefaults keys. `autoUpdateKey` keeps its old name, so the
    /// former auto-install toggle carries over as "check automatically".
    static let autoUpdateKey = "autoUpdateEnabled"
    static let lastCheckKey = "lastUpdateCheck"
    static let skippedVersionKey = "skippedUpdateVersion"
    /// How long between automatic checks.
    static let checkInterval: TimeInterval = 24 * 60 * 60
    /// How often the timer wakes to see if a check is due. Shorter than the
    /// interval so a Mac that slept through the due time catches up soon after waking.
    static let timerInterval: TimeInterval = 60 * 60

    @Published private(set) var phase: Phase = .idle
    /// Whether launch and daily checks run (they ask before installing).
    @Published private(set) var autoUpdate: Bool
    @Published private(set) var lastCheck: Date?
    /// Version the user chose to skip; automatic checks don't ask about it.
    @Published private(set) var skippedVersion: String?
    /// Version of the running app (CFBundleShortVersionString).
    let currentVersion: String

    private let source: ReleaseSource
    private let installer: UpdateInstalling
    private let prompter: UpdatePrompting
    private let defaults: UserDefaults
    private let now: () -> Date
    private var timer: Timer?

    /// Creates the updater. Automatic checks default to on when never set.
    init(
        source: ReleaseSource = GitHubReleaseSource(),
        installer: UpdateInstalling = AppBundleInstaller(),
        prompter: UpdatePrompting = AlertUpdatePrompter(),
        defaults: UserDefaults = .standard,
        currentVersion: String = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0.0.0",
        now: @escaping () -> Date = Date.init
    ) {
        self.source = source
        self.installer = installer
        self.prompter = prompter
        self.defaults = defaults
        self.currentVersion = currentVersion
        self.now = now
        self.autoUpdate = defaults.object(forKey: Self.autoUpdateKey) as? Bool ?? true
        self.lastCheck = defaults.object(forKey: Self.lastCheckKey) as? Date
        self.skippedVersion = defaults.string(forKey: Self.skippedVersionKey)
    }

    /// True while a check or install is running.
    var isBusy: Bool {
        switch phase {
        case .checking, .installing: return true
        default: return false
        }
    }

    /// Runs the launch check and starts the daily timer.
    func start() {
        Task { await launchCheck() }
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: Self.timerInterval, repeats: true) { [weak self] _ in
            Task { @MainActor in await self?.scheduledCheck() }
        }
    }

    /// Turns automatic checks on or off. Turning them on checks right away.
    func setAutoUpdate(_ enabled: Bool) {
        autoUpdate = enabled
        defaults.set(enabled, forKey: Self.autoUpdateKey)
        if enabled { Task { await check(ask: true) } }
    }

    /// The check made at launch. Skipped when automatic checks are off.
    func launchCheck() async {
        guard autoUpdate else { return }
        await check(ask: true)
    }

    /// The timer's check. Runs only when automatic checks are on and the last check is a day old.
    func scheduledCheck() async {
        guard autoUpdate, isDue else { return }
        await check(ask: true)
    }

    /// "Check now" from Settings. Never installs: a found release stays in
    /// `.available` for the Install button, even one that was skipped.
    func checkNow() async {
        await check(ask: false)
    }

    /// Installs the release that the last check found.
    func installAvailable() async {
        guard case .available(let release) = phase else { return }
        await install(release)
    }

    /// True when no check has run within `checkInterval`.
    var isDue: Bool {
        guard let lastCheck else { return true }
        return now().timeIntervalSince(lastCheck) >= Self.checkInterval
    }

    /// Asks the source for the latest release. If it is newer and `ask` is
    /// set (an automatic check), asks the user unless they skipped that version.
    private func check(ask: Bool) async {
        guard !isBusy else { return }
        phase = .checking
        do {
            let release = try await source.latest()
            let checked = now()
            lastCheck = checked
            defaults.set(checked, forKey: Self.lastCheckKey)
            guard AppVersion.isNewer(release.version, than: currentVersion) else {
                phase = .upToDate
                return
            }
            phase = .available(release)
            guard ask, release.version != skippedVersion else { return }
            switch await prompter.ask(release, currentVersion: currentVersion) {
            case .install:
                await install(release)
            case .later:
                break
            case .skip:
                skippedVersion = release.version
                defaults.set(release.version, forKey: Self.skippedVersionKey)
            }
        } catch {
            phase = .failed(Self.describe(error))
        }
    }

    /// Hands `release` to the installer. Only returns if the install failed.
    private func install(_ release: Release) async {
        phase = .installing(release)
        do {
            try await installer.install(release)
        } catch {
            phase = .failed(Self.describe(error))
        }
    }

    /// Readable text for an error.
    private static func describe(_ error: Error) -> String {
        (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
    }
}

/// Asks with a standard alert, bringing the menu bar app forward first.
struct AlertUpdatePrompter: UpdatePrompting {
    /// Shows "Update now", "Later" and "Skip this version", plus a link to the release notes when known.
    @MainActor func ask(_ release: Release, currentVersion: String) async -> UpdateChoice {
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "Dotsync \(release.version) is available"
        alert.informativeText = "You have \(currentVersion). Do you want to update now? Dotsync restarts after the update."
        alert.addButton(withTitle: "Update now")
        alert.addButton(withTitle: "Later")
        alert.addButton(withTitle: "Skip this version")
        if release.pageURL != nil { alert.addButton(withTitle: "Release notes") }
        while true {
            switch alert.runModal() {
            case .alertFirstButtonReturn: return .install
            case .alertThirdButtonReturn: return .skip
            case NSApplication.ModalResponse(rawValue: NSApplication.ModalResponse.alertThirdButtonReturn.rawValue + 1):
                if let url = release.pageURL { NSWorkspace.shared.open(url) }
            default: return .later
            }
        }
    }
}
