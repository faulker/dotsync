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

/// Checks GitHub for new releases on launch, once a day and on demand, and installs
/// them when auto-update is on. State is published for the Settings "Updates" section.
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

    /// UserDefaults keys.
    static let autoUpdateKey = "autoUpdateEnabled"
    static let lastCheckKey = "lastUpdateCheck"
    /// How long between automatic checks.
    static let checkInterval: TimeInterval = 24 * 60 * 60
    /// How often the timer wakes to see if a check is due. Shorter than the
    /// interval so a Mac that slept through the due time catches up soon after waking.
    static let timerInterval: TimeInterval = 60 * 60

    @Published private(set) var phase: Phase = .idle
    @Published private(set) var autoUpdate: Bool
    @Published private(set) var lastCheck: Date?
    /// Version of the running app (CFBundleShortVersionString).
    let currentVersion: String

    private let source: ReleaseSource
    private let installer: UpdateInstalling
    private let defaults: UserDefaults
    private let now: () -> Date
    private var timer: Timer?

    /// Creates the updater. Auto-update defaults to on when never set.
    init(
        source: ReleaseSource = GitHubReleaseSource(),
        installer: UpdateInstalling = AppBundleInstaller(),
        defaults: UserDefaults = .standard,
        currentVersion: String = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0.0.0",
        now: @escaping () -> Date = Date.init
    ) {
        self.source = source
        self.installer = installer
        self.defaults = defaults
        self.currentVersion = currentVersion
        self.now = now
        self.autoUpdate = defaults.object(forKey: Self.autoUpdateKey) as? Bool ?? true
        self.lastCheck = defaults.object(forKey: Self.lastCheckKey) as? Date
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

    /// Turns auto-update on or off. Turning it on checks right away.
    func setAutoUpdate(_ enabled: Bool) {
        autoUpdate = enabled
        defaults.set(enabled, forKey: Self.autoUpdateKey)
        if enabled { Task { await check(install: true) } }
    }

    /// The check made at launch. Skipped when auto-update is off.
    func launchCheck() async {
        guard autoUpdate else { return }
        await check(install: true)
    }

    /// The timer's check. Runs only when auto-update is on and the last check is a day old.
    func scheduledCheck() async {
        guard autoUpdate, isDue else { return }
        await check(install: true)
    }

    /// "Check now" from Settings. Installs straight away when auto-update is on;
    /// otherwise leaves a found release in `.available` for the Install button.
    func checkNow() async {
        await check(install: autoUpdate)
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

    /// Asks the source for the latest release and, if it is newer, optionally installs it.
    private func check(install: Bool) async {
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
            if install { await self.install(release) }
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
