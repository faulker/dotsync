import Foundation

/// Per-tool actions the popover can offer, decided from entry statuses.
enum ToolAction: String, CaseIterable, Identifiable {
    /// Install the app or package.
    case install
    /// Move this Mac's existing config into the store and link it back.
    case adopt
    /// Replace this Mac's config with the synced copy from the store (core `link`).
    case useSynced
    /// The template is new or changed on this Mac and must be approved first.
    case review
    /// Turn on a tool synced from another Mac: review if needed, install, link.
    case setup
    /// Install a newer GitHub release.
    case update

    var id: String { rawValue }

    /// Button label.
    var title: String {
        switch self {
        case .install: return "Install"
        case .adopt: return "Adopt"
        case .useSynced: return "Use synced"
        case .review: return "Review"
        case .setup: return "Set up"
        case .update: return "Update"
        }
    }

    /// Hover help explaining what the button does.
    var help: String {
        switch self {
        case .install: return "Install this app on this Mac"
        case .adopt: return "Move this Mac's current config into dotsync so it syncs to your other Macs"
        case .useSynced: return "Replace this Mac's config with the synced copy (the old one is backed up)"
        case .review: return "This template is new or was changed on another Mac. Check what it runs before dotsync uses it"
        case .setup: return "Install this tool on this Mac and use your synced config"
        case .update: return "Install the latest release of this tool"
        }
    }
}

/// Conflicts for one tool, for the grouped Conflicts window.
struct ConflictGroup: Identifiable {
    /// Tool name, or "Other" when no tool owns the folder.
    let title: String
    /// Store folder the conflicts live under.
    let folder: String
    let conflicts: [Conflict]

    var id: String { folder }
}

/// Shared app state. Core calls run off the main thread; results publish on the main actor.
@MainActor
final class AppModel: ObservableObject {
    @Published private(set) var status: EngineStatus?
    @Published private(set) var tools: [ToolInfo] = []
    @Published private(set) var conflicts: [Conflict] = []
    @Published private(set) var targets: [TargetInfo] = []
    @Published private(set) var settings: Settings?
    @Published private(set) var logs: [LogEvent] = []
    @Published private(set) var logLevel: LogLevel = .info
    @Published private(set) var lastError: String?
    @Published private(set) var busyTool: String?
    @Published private(set) var busyAction: String?
    @Published private(set) var connectionOk: Bool?
    @Published private(set) var connectionMessage: String?
    @Published private(set) var connectionTargetId: String?
    @Published private(set) var launchAtLogin: Bool
    @Published private(set) var templatesDir: String = ""
    /// Tool whose template review the Settings window should open next.
    @Published private(set) var reviewRequest: String?
    /// A setup waiting on the user: this Mac's config differs from the synced one.
    @Published private(set) var setupChoice: SetupPlan?
    /// Tool whose setup waits for the user to pick one of its config profiles.
    @Published private(set) var profileChoice: ToolInfo?
    /// Tools whose profile was picked for the setup in progress.
    private var profilePicked: Set<String> = []
    /// Tool whose setup continues once its review is approved.
    private(set) var pendingSetup: String?
    /// Newer GitHub releases by tool name, from the last update check.
    @Published private(set) var updates: [String: UpdateInfo] = [:]
    /// When tool updates were last checked, to throttle background checks.
    private(set) var lastUpdateCheck: Date?
    /// Background update checks run at most this often.
    static let updateCheckInterval: TimeInterval = 6 * 60 * 60
    /// Last sync time seen from the engine, to refresh after a pass.
    private var lastSeenSync: Int64?

    let client: CoreClient
    private let login: LoginItemControlling
    private var bridge: ObserverBridge?

    /// Creates the model around a core client (live or mock) and a login-item controller.
    init(client: CoreClient, login: LoginItemControlling = SystemLoginItem()) {
        self.client = client
        self.login = login
        self.launchAtLogin = login.isEnabled
    }

    /// Loads status, tools and conflicts from the core; failures land in `lastError`.
    func refresh() async {
        let client = self.client
        let result = await Task.detached { () -> Result<(EngineStatus, [ToolInfo], [Conflict], [TargetInfo]), Error> in
            Result {
                // Picks up templates a sync pulled from another Mac.
                _ = try client.reloadTemplates()
                return (try client.status(), try client.tools(), try client.conflicts(), try client.targets())
            }
        }.value
        switch result {
        case .success(let (status, tools, conflicts, targets)):
            self.status = status
            self.tools = tools
            self.conflicts = conflicts
            self.targets = targets
            self.lastError = nil
        case .failure(let error):
            self.lastError = Self.describe(error)
        }
    }

    /// Loads settings, targets and the templates folder path.
    func loadSettings() async {
        let client = self.client
        templatesDir = client.templatesDir()
        let result = await Task.detached { () -> Result<(Settings, [TargetInfo]), Error> in
            Result { (try client.settings(), try client.targets()) }
        }.value
        switch result {
        case .success(let (settings, targets)):
            self.settings = settings
            self.targets = targets
            self.lastError = nil
        case .failure(let error):
            self.lastError = Self.describe(error)
        }
    }

    /// Runs a sync pass on the core, then refreshes; failures land in `lastError`.
    func syncNow() async {
        let client = self.client
        guard await perform({ try client.syncNow() }) else { return }
        await refresh()
    }

    /// Runs a sync pass against one target, then refreshes.
    func syncTarget(_ id: String) async {
        let client = self.client
        guard await perform({ try client.syncTarget(id: id) }) else { return }
        await refresh()
    }

    /// The S3 target, if one is configured (only one is allowed).
    var s3Target: TargetInfo? { targets.first { $0.kind == "s3" } }

    /// The folder target, if one is configured (only one is allowed).
    var folderTarget: TargetInfo? { targets.first { $0.kind == "folder" } }

    /// True when both kinds are configured, so "Sync all" is worth showing.
    var showsSyncAll: Bool { targets.count > 1 }

    /// Last-pass result for one target, if the engine has one.
    func targetStatus(_ id: String) -> TargetStatus? {
        status?.perTarget.first { $0.targetId == id }
    }

    /// Which buttons a tool row shows. Fully linked or copied tools show none.
    /// - missing_store: nothing synced yet, so this Mac's config can be adopted.
    /// - conflict: real files sit where the synced copy belongs; either side can win.
    /// - missing_live, wrong_target, stale: the synced copy is not in place yet.
    func actions(for tool: ToolInfo) -> [ToolAction] {
        // A tool that is off (for example, synced from another Mac) is set up as a whole.
        guard tool.enabled else { return [.setup] }
        // Nothing runs for an unapproved template, so review is the only choice.
        guard tool.approved else { return [.review] }
        var actions: [ToolAction] = []
        if tool.installMethod != "none" && !tool.installed { actions.append(.install) }
        let statuses = Set(tool.entries.map(\.status))
        if !statuses.isDisjoint(with: ["missing_store", "conflict"]) { actions.append(.adopt) }
        if !statuses.isDisjoint(with: ["conflict", "missing_live", "wrong_target", "stale"]) { actions.append(.useSynced) }
        if tool.installed, let update = updates[tool.name], !update.latest.isEmpty { actions.append(.update) }
        return actions
    }

    /// Runs one tool action.
    func run(_ action: ToolAction, on tool: String) async {
        switch action {
        case .install: await installTool(tool)
        case .adopt: await adoptTool(tool)
        case .useSynced: await linkTool(tool)
        case .review: requestReview(tool)
        case .setup: await setupTool(tool)
        case .update: await updateTool(tool)
        }
    }

    /// Checks for newer GitHub releases. Without `force`, skips when the last
    /// check was under `updateCheckInterval` ago. Per-tool check failures are
    /// shown in `lastError`.
    func checkForUpdates(force: Bool = false, now: Date = Date()) async {
        if !force, let last = lastUpdateCheck, now.timeIntervalSince(last) < Self.updateCheckInterval { return }
        lastUpdateCheck = now
        let client = self.client
        let result = await Task.detached { Result { try client.checkUpdates() } }.value
        switch result {
        case .success(let infos):
            updates = Dictionary(infos.filter { $0.error.isEmpty }.map { ($0.tool, $0) }, uniquingKeysWith: { a, _ in a })
            let failed = infos.filter { !$0.error.isEmpty }
            if !failed.isEmpty {
                lastError = failed.map { "\($0.tool): \($0.error)" }.joined(separator: "\n")
            }
        case .failure(let error):
            lastError = Self.describe(error)
        }
    }

    /// Installs the latest release of a GitHub release tool, then refreshes.
    func updateTool(_ name: String) async {
        await runTool(name, action: "Updating") { client in
            let report = try client.updateTool(name: name)
            if report.outcome != "installed" { throw DotsyncError.Message(message: report.detail) }
        }
        if lastError == nil { updates[name] = nil }
    }

    /// Runs a tool's setup script now, then refreshes.
    func runSetupScript(_ name: String) async {
        await runTool(name, action: "Running setup") { client in
            _ = try client.runSetupScript(name: name)
        }
    }

    /// Sets up a tool that is off. An unapproved template goes to review first
    /// and setup continues after approval. If this Mac already has its own
    /// config that differs from the synced one, `setupChoice` asks which to keep.
    func setupTool(_ name: String) async {
        guard let tool = tools.first(where: { $0.name == name }) else { return }
        guard tool.approved else {
            pendingSetup = name
            requestReview(name)
            return
        }
        // A tool with several config profiles asks which one this Mac uses first.
        if tool.profiles.count > 1, !profilePicked.contains(name) {
            profileChoice = tool
            return
        }
        profilePicked.remove(name)
        let client = self.client
        let result = await Task.detached { Result { try client.setupPlan(name: name) } }.value
        switch result {
        case .success(let plan) where !plan.choices.isEmpty:
            setupChoice = plan
        case .success:
            await finishSetup(name, keepLocal: false)
        case .failure(let error):
            lastError = Self.describe(error)
        }
    }

    /// Answers the setup profile question (nil cancels the setup), then continues the setup.
    func resolveProfileChoice(_ profile: String?) async {
        guard let tool = profileChoice else { return }
        profileChoice = nil
        guard let profile else { return }
        if profile != tool.profile {
            await setToolProfile(tool.name, profile: profile, source: .synced)
            guard lastError == nil else { return }
        }
        profilePicked.insert(tool.name)
        await setupTool(tool.name)
    }

    /// Switches a tool on this Mac to a config profile (creating it from
    /// `source` when it is new), then refreshes.
    func setToolProfile(_ name: String, profile: String, source: ProfileSource) async {
        lastError = nil
        await runTool(name, action: "Switching profile") { client in
            try Self.throwOnFailedRows(client.setToolProfile(name: name, profile: profile, source: source))
        }
    }

    /// One muted line about a tool's config files: its profile (when it has
    /// several), when they last changed and where, and when they last synced.
    /// Nil when there is nothing to say yet.
    nonisolated static func activityText(_ tool: ToolInfo, now: Date = Date()) -> String? {
        var parts: [String] = []
        if tool.profiles.count > 1 { parts.append("Profile: \(tool.profile)") }
        if tool.lastChangedUnix > 0 {
            let when = relative(tool.lastChangedUnix, now: now)
            if tool.lastChangedHere {
                parts.append("Changed \(when) on this Mac")
            } else if !tool.lastChangedBy.isEmpty {
                parts.append("Changed \(when) on \(tool.lastChangedBy)")
            } else {
                parts.append("Changed \(when)")
            }
            if tool.lastSyncedUnix == 0 || (tool.lastChangedHere && tool.lastChangedUnix > tool.lastSyncedUnix) {
                parts.append("not synced yet")
            } else {
                parts.append("synced \(relative(tool.lastSyncedUnix, now: now))")
            }
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// "just now", "5 min. ago", "2 hr. ago" and so on.
    nonisolated static func relative(_ unix: Int64, now: Date) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(unix))
        if abs(now.timeIntervalSince(date)) < 60 { return "just now" }
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .short
        return formatter.localizedString(for: date, relativeTo: now)
    }

    /// Drops a setup that was waiting on a review the user closed.
    func cancelPendingSetup() {
        pendingSetup = nil
    }

    /// Answers the pending setup question (nil cancels it).
    func resolveSetupChoice(keepLocal: Bool?) async {
        guard let plan = setupChoice else { return }
        setupChoice = nil
        guard let keepLocal else { return }
        await finishSetup(plan.tool, keepLocal: keepLocal)
    }

    /// Runs the core setup (enable, install, link) and refreshes.
    private func finishSetup(_ name: String, keepLocal: Bool) async {
        await runTool(name, action: "Setting up") { client in
            try Self.throwOnFailedRows(client.setupTool(name: name, keepLocal: keepLocal))
        }
    }

    /// Asks the Settings window to open the review for `tool`.
    func requestReview(_ tool: String) {
        reviewRequest = tool
    }

    /// Loads what `tool`'s template would do, consuming any pending review request.
    func review(_ tool: String) async -> TemplateReview? {
        if reviewRequest == tool { reviewRequest = nil }
        let client = self.client
        let result = await Task.detached { Result { try client.templateReview(name: tool) } }.value
        switch result {
        case .success(let review):
            lastError = nil
            return review
        case .failure(let error):
            lastError = Self.describe(error)
            return nil
        }
    }

    /// Approves the reviewed template content, then refreshes. Returns true on success.
    @discardableResult
    func approve(_ review: TemplateReview) async -> Bool {
        let client = self.client
        let name = review.name
        let hash = review.hash
        guard await perform({ try client.approveTemplate(name: name, hash: hash) }) else { return false }
        await refresh()
        if pendingSetup == name {
            pendingSetup = nil
            await setupTool(name)
        }
        return true
    }

    /// Conflicts grouped by the tool whose store folder holds them, sorted by title.
    var conflictGroups: [ConflictGroup] {
        let byFolder = Dictionary(grouping: conflicts) { Self.folder(of: $0.path) }
        return byFolder.map { folder, items in
            // A profile's folder is "<store folder>@<profile>".
            let parts = folder.split(separator: "@", maxSplits: 1).map(String.init)
            let base = parts.first ?? folder
            let title: String
            if let tool = tools.first(where: { $0.storeFolder == base }) {
                title = parts.count > 1 ? "\(tool.name) (\(parts[1]))" : tool.name
            } else {
                title = folder.isEmpty ? "Other" : folder
            }
            return ConflictGroup(title: title, folder: folder,
                                 conflicts: items.sorted { $0.path < $1.path })
        }
        .sorted { $0.title.localizedCaseInsensitiveCompare($1.title) == .orderedAscending }
    }

    /// First path segment of a store key (the tool's store folder).
    nonisolated static func folder(of path: String) -> String {
        let parts = path.split(separator: "/", maxSplits: 1)
        return parts.count > 1 ? String(parts[0]) : ""
    }

    /// A store key without its tool folder, for display.
    nonisolated static func fileName(of path: String) -> String {
        let parts = path.split(separator: "/", maxSplits: 1)
        return parts.count > 1 ? String(parts[1]) : path
    }

    /// Fetches both sides of a conflict for the diff preview. Errors land in `lastError`.
    func conflictVersions(_ conflict: Conflict) async -> ConflictVersions? {
        let client = self.client
        let targetId = conflict.targetId
        let path = conflict.path
        let result = await Task.detached { Result { try client.conflictVersions(targetId: targetId, path: path) } }.value
        switch result {
        case .success(let versions): return versions
        case .failure(let error):
            lastError = Self.describe(error)
            return nil
        }
    }

    /// Resolves every conflict in a group the same way, stopping at the first failure.
    func resolveAll(_ group: ConflictGroup, resolution: Resolution) async {
        let client = self.client
        for conflict in group.conflicts {
            let targetId = conflict.targetId
            let path = conflict.path
            guard await perform({ try client.resolve(targetId: targetId, path: path, resolution: resolution) }) else { break }
        }
        await refresh()
    }

    /// Pauses or resumes syncing, then refreshes.
    func setPaused(_ paused: Bool) async {
        let client = self.client
        guard await perform({ paused ? try client.pause() : try client.resume() }) else { return }
        await refresh()
    }

    /// Installs one tool, then refreshes so the row shows the new install state.
    func installTool(_ name: String) async {
        await runTool(name, action: "Installing") { client in
            _ = try client.install(tool: name, dryRun: false)
        }
    }

    /// Links one tool, then refreshes so the row shows the new link state.
    func linkTool(_ name: String) async {
        await runTool(name, action: "Linking") { client in
            try Self.throwOnFailedRows(client.link(tool: name, dryRun: false))
        }
    }

    /// Adopts one tool's live files into the store, then refreshes.
    func adoptTool(_ name: String) async {
        await runTool(name, action: "Adopting") { client in
            try Self.throwOnFailedRows(client.adopt(tool: name, force: false, dryRun: false))
        }
    }

    /// Saves an S3 target. The secret goes through the core's Keychain API, then targets reload.
    /// Blank keys on an edit keep the saved ones. Returns true on success.
    @discardableResult
    func saveS3(id: String, endpoint: String, region: String, bucket: String, prefix: String, pathStyle: Bool, accessKey: String, secretKey: String) async -> Bool {
        let client = self.client
        guard await perform({
            try client.upsertS3Target(id: id, endpoint: endpoint, region: region, bucket: bucket, prefix: prefix, pathStyle: pathStyle, accessKey: accessKey, secretKey: secretKey)
        }) else { return false }
        connectionOk = nil
        connectionMessage = nil
        await loadSettings()
        return true
    }

    /// Saves a folder target, then reloads the target list. Returns true on success.
    @discardableResult
    func saveFolder(id: String, path: String) async -> Bool {
        let client = self.client
        guard await perform({ try client.upsertFolderTarget(id: id, path: path) }) else { return false }
        await loadSettings()
        return true
    }

    /// Removes a target, then reloads the target list.
    func removeTarget(_ id: String) async {
        let client = self.client
        guard await perform({ try client.removeTarget(id: id) }) else { return }
        await loadSettings()
    }

    /// Checks one target and records success or the core's error message.
    func testConnection(id: String) async {
        connectionTargetId = id
        connectionOk = nil
        connectionMessage = "Testing..."
        let client = self.client
        let result = await Task.detached { Result { try client.testTarget(id: id) } }.value
        switch result {
        case .success:
            connectionOk = true
            connectionMessage = "Connected"
            lastError = nil
        case .failure(let error):
            connectionOk = false
            connectionMessage = Self.describe(error)
        }
    }

    /// Saves machine name and sync intervals.
    func saveSettings(machineName: String, pollIntervalSecs: UInt64, debounceSecs: UInt64) async {
        let client = self.client
        let next = Settings(machineName: machineName, pollIntervalSecs: pollIntervalSecs, debounceSecs: debounceSecs)
        guard await perform({ try client.updateSettings(settings: next) }) else { return }
        await loadSettings()
    }

    /// Enables or disables a tool, then refreshes the tool list.
    func setToolEnabled(_ name: String, enabled: Bool) async {
        let client = self.client
        guard await perform({ try client.setToolEnabled(name: name, enabledFlag: enabled) }) else { return }
        await refresh()
    }

    /// Deletes a tool's template (its files and store data stay), then refreshes.
    func deleteTool(_ name: String) async {
        let client = self.client
        guard await perform({ try client.deleteTemplate(name: name) }) else { return }
        await refresh()
    }

    /// Imports a backup folder into the store, then refreshes.
    func importFolder(_ path: String) async {
        let client = self.client
        guard await perform({ _ = try client.importFolder(folder: path, dryRun: false) }) else { return }
        await refresh()
    }

    /// Loads recent logs at the current level filter.
    func loadLogs() async {
        let client = self.client
        let level = logLevel
        let result = await Task.detached { Result { try client.recentLogs(limit: 200, minLevel: level) } }.value
        switch result {
        case .success(let logs):
            self.logs = logs
            self.lastError = nil
        case .failure(let error):
            self.lastError = Self.describe(error)
        }
    }

    /// Changes the log filter and reloads.
    func setLogLevel(_ level: LogLevel) async {
        logLevel = level
        await loadLogs()
    }

    /// Resolves one conflict, then refreshes so a cleared conflict leaves the list.
    func resolve(_ conflict: Conflict, resolution: Resolution) async {
        let client = self.client
        let targetId = conflict.targetId
        let path = conflict.path
        guard await perform({ try client.resolve(targetId: targetId, path: path, resolution: resolution) }) else { return }
        await refresh()
    }

    /// Applies the login-item toggle and mirrors the controller's status afterward.
    func setLaunchAtLogin(_ enabled: Bool) {
        do {
            try login.setEnabled(enabled)
            launchAtLogin = login.isEnabled
            lastError = nil
        } catch {
            lastError = Self.describe(error)
            launchAtLogin = login.isEnabled
        }
    }

    /// Re-reads the login-item controller. Used when something else changes the registration.
    func refreshLoginStatus() {
        launchAtLogin = login.isEnabled
    }

    /// Starts engine watching so status updates push into the model.
    func startWatching() {
        let bridge = ObserverBridge(
            onStatus: { [weak self] status in
                guard let self else { return }
                self.status = status
                // A finished pass may have pulled new templates or configs.
                if status.lastSyncUnix != self.lastSeenSync {
                    self.lastSeenSync = status.lastSyncUnix
                    Task { await self.refresh() }
                }
            },
            onLog: { [weak self] event in
                self?.appendLog(event)
            },
            onConflict: { [weak self] conflict in
                self?.upsertConflict(conflict)
            }
        )
        self.bridge = bridge
        let client = self.client
        Task {
            let result = await Task.detached { Result { try client.startWatching(observer: bridge) } }.value
            if case .failure(let error) = result { lastError = Self.describe(error) }
        }
    }

    /// Menu bar symbol for the current engine state. Conflicts win over idle.
    var iconName: String {
        guard let status else { return "arrow.triangle.2.circlepath" }
        switch status.state {
        case .syncing:
            return "arrow.triangle.2.circlepath"
        case .error:
            return "exclamationmark.circle"
        case .paused:
            return "pause.circle"
        case .idle:
            return status.conflictCount > 0 ? "exclamationmark.triangle" : "checkmark.circle"
        }
    }

    /// True when the menu bar should show the dotsync mark (idle, no conflicts).
    var usesBrandIcon: Bool { iconName == "checkmark.circle" }

    /// Short text for the popover header.
    var statusText: String {
        guard let status else { return lastError == nil ? "Loading..." : "Unavailable" }
        switch status.state {
        case .idle:
            switch status.conflictCount {
            case 0: return "Up to date"
            case 1: return "1 conflict"
            default: return "\(status.conflictCount) conflicts"
            }
        case .syncing: return "Syncing..."
        case .paused: return "Paused"
        case .error: return "Sync error"
        }
    }

    /// Muted last-sync line. Never synced when the core has no timestamp yet.
    var lastSyncText: String {
        guard let status else { return "Last sync: Never" }
        return "Last sync: \(formatUnix(status.lastSyncUnix))"
    }

    /// True only when the core reports Homebrew is missing.
    var showsHomebrewBanner: Bool { !client.brewAvailable() }

    /// True while a sync pass is running, so pause is hidden in favor of the status line.
    var isPaused: Bool {
        if case .paused = status?.state { return true }
        return false
    }

    /// Turns a thrown error into a user-facing message.
    nonisolated static func describe(_ error: Error) -> String {
        if case DotsyncError.Message(let message) = error { return message }
        return String(describing: error)
    }

    /// Runs one tool action, publishing progress, then refreshes on success.
    private func runTool(_ name: String, action: String, work: @escaping @Sendable (CoreClient) throws -> Void) async {
        busyTool = name
        busyAction = action
        defer {
            busyTool = nil
            busyAction = nil
        }
        let client = self.client
        let ok = await perform({ try work(client) })
        // Refresh even on failure, since some entries may have changed; keep the error visible.
        let error = lastError
        await refresh()
        if !ok { lastError = error }
    }

    /// The core reports per-entry failures as `error` rows instead of throwing.
    /// Turns any such rows into one error naming each path and its reason.
    nonisolated static func throwOnFailedRows(_ reports: [LinkReport]) throws {
        let failed = reports.filter { $0.action == "error" }
        guard !failed.isEmpty else { return }
        let lines = failed.map { $0.live.isEmpty ? $0.detail : "\($0.live): \($0.detail)" }
        throw DotsyncError.Message(message: lines.joined(separator: "\n"))
    }

    /// Runs a core call off the main thread. On failure, sets `lastError` and returns false.
    private func perform(_ work: @escaping @Sendable () throws -> Void) async -> Bool {
        let result = await Task.detached { Result { try work() } }.value
        if case .failure(let error) = result {
            lastError = Self.describe(error)
            return false
        }
        return true
    }

    /// Keeps a newly arrived log line when it passes the current filter.
    private func appendLog(_ event: LogEvent) {
        guard event.level >= logLevel else { return }
        logs.insert(event, at: 0)
        if logs.count > 200 { logs.removeLast(logs.count - 200) }
    }

    /// Inserts or replaces a conflict pushed by the engine.
    private func upsertConflict(_ conflict: Conflict) {
        if let index = conflicts.firstIndex(where: { $0.targetId == conflict.targetId && $0.path == conflict.path }) {
            conflicts[index] = conflict
        } else {
            conflicts.append(conflict)
        }
        if var status {
            status.conflictCount = UInt64(conflicts.count)
            self.status = status
        }
    }
}

/// Log levels ordered so a filter can drop quieter events. Matches the Rust enum order.
extension LogLevel: Comparable {
    /// Info < Warn < Error.
    public static func < (lhs: LogLevel, rhs: LogLevel) -> Bool {
        lhs.rank < rhs.rank
    }

    /// Sort key matching the UniFFI discriminant.
    private var rank: Int {
        switch self {
        case .info: return 1
        case .warn: return 2
        case .error: return 3
        }
    }
}

/// Which tools the settings list shows, by enabled state.
enum ToolFilter: String, CaseIterable, Identifiable {
    case all = "All"
    case enabled = "Enabled"
    case disabled = "Disabled"

    var id: String { rawValue }

    /// Tools matching this filter whose name contains `query` (case-insensitive; blank matches all).
    func apply(_ tools: [ToolInfo], query: String) -> [ToolInfo] {
        let query = query.trimmingCharacters(in: .whitespaces)
        return tools.filter { tool in
            let stateMatches: Bool
            switch self {
            case .all: stateMatches = true
            case .enabled: stateMatches = tool.enabled
            case .disabled: stateMatches = !tool.enabled
            }
            return stateMatches && (query.isEmpty
                || tool.name.localizedCaseInsensitiveContains(query)
                || tool.category.localizedCaseInsensitiveContains(query))
        }
    }
}

/// Tools that share a category, for grouped lists.
struct ToolGroup: Identifiable, Equatable {
    /// Category name; empty for uncategorized tools.
    let category: String
    /// The group's tools, in their original order.
    let tools: [ToolInfo]

    var id: String { category }

    /// Header text: the category, or "Other" for uncategorized tools.
    var title: String { category.isEmpty ? "Other" : category }

    /// Groups `tools` by category (case-insensitive, first spelling wins), named
    /// categories A to Z and uncategorized last. Tool order is kept within a group.
    static func make(_ tools: [ToolInfo]) -> [ToolGroup] {
        var order: [String] = []
        var names: [String: String] = [:]
        var members: [String: [ToolInfo]] = [:]
        for tool in tools {
            let name = tool.category.trimmingCharacters(in: .whitespaces)
            let key = name.lowercased()
            if members[key] == nil {
                order.append(key)
                names[key] = name
            }
            members[key, default: []].append(tool)
        }
        return order
            .sorted { a, b in
                if a.isEmpty != b.isEmpty { return b.isEmpty }
                return names[a]!.localizedCaseInsensitiveCompare(names[b]!) == .orderedAscending
            }
            .map { ToolGroup(category: names[$0]!, tools: members[$0]!) }
    }

    /// Distinct non-empty categories used by `tools`, A to Z.
    static func categories(_ tools: [ToolInfo]) -> [String] {
        make(tools).map(\.category).filter { !$0.isEmpty }
    }

    /// True when grouping adds anything: at least one tool has a category.
    static func hasCategories(_ tools: [ToolInfo]) -> Bool {
        tools.contains { !$0.category.trimmingCharacters(in: .whitespaces).isEmpty }
    }
}
