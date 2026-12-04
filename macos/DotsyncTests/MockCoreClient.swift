import Foundation
@testable import Dotsync

/// One S3 target save, including the secret the core would put in the Keychain.
struct S3Save: Equatable {
    var id: String
    var endpoint: String
    var region: String
    var bucket: String
    var prefix: String
    var pathStyle: Bool
    var accessKey: String
    var secretKey: String
}

/// Test double recording calls and returning canned values.
final class MockCoreClient: CoreClient, @unchecked Sendable {
    var statusResult: Result<EngineStatus, Error> = .success(
        EngineStatus(state: .idle, lastSyncUnix: 0, perTarget: [], conflictCount: 0))
    var toolsResult: [ToolInfo] = []
    var conflictsResult: [Conflict] = []
    var targetsResult: [TargetInfo] = []
    var settingsResult = Settings(machineName: "test-mac", pollIntervalSecs: 300, debounceSecs: 10)
    var logsResult: [LogEvent] = []
    var syncError: Error?
    var testError: Error?
    var brewIsAvailable = true
    var homebrewCommand = "/bin/bash install"
    var templatesPath = "/tmp/dotsync-templates"
    var previewResult: Result<String, Error> = .success("")
    var saveResult: Result<String, Error> = .success("/tmp/dotsync-templates/tool.toml")
    var discoveredApps: Result<[AppCandidate], Error> = .success([])
    var pathSuggestions: [PathSuggestion] = []
    var storeNameResult = ""
    var toolDraftResult: Result<ToolDraft, Error> = .failure(CocoaError(.fileNoSuchFile))
    var updateResult: Result<String, Error> = .success("/tmp/dotsync-templates/tool.toml")
    var deleteError: Error?
    private(set) var editPreviews: [(original: String, draft: ToolDraft)] = []
    private(set) var updates: [(original: String, draft: ToolDraft)] = []
    private(set) var deletedTools: [String] = []
    private(set) var syncNowCalls = 0
    private(set) var syncTargetCalls: [String] = []
    private(set) var approvals: [(name: String, hash: String)] = []
    private(set) var reloadCalls = 0
    /// Plan `setupPlan` returns; nil means no choices.
    var setupPlanResult: SetupPlan?
    private(set) var setupCalls: [(name: String, keepLocal: Bool)] = []
    /// What `checkUpdates` returns.
    var checkUpdatesResult: Result<[UpdateInfo], Error> = .success([])
    private(set) var checkUpdatesCalls = 0
    /// Outcome `updateTool` reports ("installed" or "failed").
    var updateToolOutcome = "installed"
    private(set) var updateToolCalls: [String] = []
    private(set) var setupScriptCalls: [String] = []
    var versionsResult: Result<ConflictVersions, Error> = .success(
        ConflictVersions(local: "a\nb", remote: "a\nc", localMissing: false, remoteMissing: false, binary: false))
    private(set) var versionsCalls: [String] = []
    private(set) var installCalls: [String?] = []
    private(set) var linkCalls: [String?] = []
    private(set) var adoptCalls: [String] = []
    private(set) var adoptDetails: [(tool: String, force: Bool, dryRun: Bool)] = []
    /// Report rows `adopt` returns, chosen by the dryRun flag.
    var adoptReports: (Bool) -> [LinkReport] = { _ in [] }
    private(set) var previewedDrafts: [ToolDraft] = []
    private(set) var savedDrafts: [ToolDraft] = []
    private(set) var suggestPathsCalls: [(name: String, bundleId: String?)] = []
    private(set) var s3Saves: [S3Save] = []
    private(set) var testedTargets: [String] = []
    private(set) var lastLogLevel: LogLevel?
    private(set) var resolutions: [(targetId: String, path: String, resolution: Resolution)] = []
    private(set) var profileCalls: [(name: String, profile: String, source: ProfileSource)] = []

    /// Returns the canned status or throws.
    func status() throws -> EngineStatus { try statusResult.get() }
    /// Returns the canned tools.
    func tools() throws -> [ToolInfo] { toolsResult }
    /// Returns the canned conflicts.
    func conflicts() throws -> [Conflict] { conflictsResult }
    /// Counts the call, throwing `syncError` when set.
    func syncNow() throws {
        syncNowCalls += 1
        if let syncError { throw syncError }
    }
    /// A canned review for `name`.
    func templateReview(name: String) throws -> TemplateReview {
        TemplateReview(name: name, text: "name = \"\(name)\"", hash: "h-\(name)", approved: false,
                       commands: ["install script: sh -c \"true\""], livePaths: ["~/.\(name)rc"])
    }
    /// Counts reloads; templates never change in the mock.
    func reloadTemplates() throws -> [String] {
        reloadCalls += 1
        return []
    }
    /// The canned plan, or one with no choices.
    func setupPlan(name: String) throws -> SetupPlan {
        setupPlanResult ?? SetupPlan(tool: name, installed: true, choices: [])
    }
    /// Records the call and marks the tool enabled.
    func setupTool(name: String, keepLocal: Bool) throws -> [LinkReport] {
        setupCalls.append((name, keepLocal))
        if let index = toolsResult.firstIndex(where: { $0.name == name }) { toolsResult[index].enabled = true }
        return []
    }
    /// Records the call.
    func runSetupScript(name: String) throws -> LinkReport {
        setupScriptCalls.append(name)
        return LinkReport(tool: name, live: "", action: "setup_script", detail: "")
    }
    /// Records the call and makes `profile` the tool's active (and listed) profile.
    func setToolProfile(name: String, profile: String, source: ProfileSource) throws -> [LinkReport] {
        profileCalls.append((name, profile, source))
        if let index = toolsResult.firstIndex(where: { $0.name == name }) {
            toolsResult[index].profile = profile
            if !toolsResult[index].profiles.contains(profile) { toolsResult[index].profiles.append(profile) }
        }
        return []
    }
    /// Counts calls and returns the canned result.
    func checkUpdates() throws -> [UpdateInfo] {
        checkUpdatesCalls += 1
        return try checkUpdatesResult.get()
    }
    /// Records the call and reports `updateToolOutcome`.
    func updateTool(name: String) throws -> InstallReport {
        updateToolCalls.append(name)
        return InstallReport(tool: name, outcome: updateToolOutcome, detail: updateToolOutcome == "installed" ? "v2" : "boom")
    }
    /// Records the approval and marks the tool approved.
    func approveTemplate(name: String, hash: String) throws {
        guard hash == "h-\(name)" else { throw DotsyncError.Message(message: "changed") }
        approvals.append((name, hash))
        if let index = toolsResult.firstIndex(where: { $0.name == name }) { toolsResult[index].approved = true }
    }
    /// Records the target, throwing `syncError` when set.
    func syncTarget(id: String) throws {
        syncTargetCalls.append(id)
        if let syncError { throw syncError }
    }
    /// Records the path and returns the canned versions.
    func conflictVersions(targetId: String, path: String) throws -> ConflictVersions {
        versionsCalls.append(path)
        return try versionsResult.get()
    }
    /// Returns the canned Homebrew flag.
    func brewAvailable() -> Bool { brewIsAvailable }
    /// Returns the canned installer command.
    func installHomebrewCommand() -> String { homebrewCommand }
    /// Marks the tool installed and records the call.
    func install(tool: String?, dryRun: Bool) throws -> [InstallReport] {
        installCalls.append(tool)
        if let tool, let index = toolsResult.firstIndex(where: { $0.name == tool }) {
            toolsResult[index].installed = true
        }
        return [InstallReport(tool: tool ?? "", outcome: "installed", detail: "")]
    }
    /// Marks the tool's entries linked and records the call.
    func link(tool: String?, dryRun: Bool) throws -> [LinkReport] {
        linkCalls.append(tool)
        if let tool, let index = toolsResult.firstIndex(where: { $0.name == tool }) {
            toolsResult[index].entries = toolsResult[index].entries.map { entry in
                EntryInfo(live: entry.live, store: entry.store, strategy: entry.strategy, status: "linked")
            }
        }
        return []
    }
    /// Marks the tool's entries linked after adopt and records the call.
    func adopt(tool: String, force: Bool, dryRun: Bool) throws -> [LinkReport] {
        adoptCalls.append(tool)
        adoptDetails.append((tool, force, dryRun))
        if let index = toolsResult.firstIndex(where: { $0.name == tool }) {
            toolsResult[index].entries = toolsResult[index].entries.map { entry in
                EntryInfo(live: entry.live, store: entry.store, strategy: entry.strategy, status: "linked")
            }
        }
        return adoptReports(dryRun)
    }
    /// Unused by the view model tests.
    func unlink(tool: String?, dryRun: Bool) throws -> [LinkReport] { [] }
    /// Marks the engine paused.
    func pause() throws {
        statusResult = .success(EngineStatus(state: .paused, lastSyncUnix: 0, perTarget: [], conflictCount: 0))
    }
    /// Marks the engine idle.
    func resume() throws {
        statusResult = .success(EngineStatus(state: .idle, lastSyncUnix: 0, perTarget: [], conflictCount: 0))
    }
    /// Records the filter and returns the canned events.
    func recentLogs(limit: UInt64, minLevel: LogLevel) throws -> [LogEvent] {
        lastLogLevel = minLevel
        return logsResult
    }
    /// Records the resolution and drops that conflict.
    func resolve(targetId: String, path: String, resolution: Resolution) throws {
        resolutions.append((targetId, path, resolution))
        conflictsResult.removeAll { $0.targetId == targetId && $0.path == path }
    }
    /// No-op.
    func startWatching(observer: SyncObserver?) throws {}
    /// No-op.
    func stopWatching() throws {}
    /// Returns the canned targets.
    func targets() throws -> [TargetInfo] { targetsResult }
    /// Records the save, including the secret, and adds the target.
    func upsertS3Target(id: String, endpoint: String, region: String, bucket: String, prefix: String, pathStyle: Bool, accessKey: String, secretKey: String) throws {
        s3Saves.append(S3Save(id: id, endpoint: endpoint, region: region, bucket: bucket, prefix: prefix, pathStyle: pathStyle, accessKey: accessKey, secretKey: secretKey))
        targetsResult.removeAll { $0.id == id }
        targetsResult.append(TargetInfo(id: id, kind: "s3", endpoint: endpoint, region: region, bucket: bucket, prefix: prefix, pathStyle: pathStyle, path: "", hasSecret: true))
    }
    /// Records a folder target.
    func upsertFolderTarget(id: String, path: String) throws {
        targetsResult.removeAll { $0.id == id }
        targetsResult.append(TargetInfo(id: id, kind: "folder", endpoint: "", region: "", bucket: "", prefix: "", pathStyle: false, path: path, hasSecret: true))
    }
    /// Drops a target.
    func removeTarget(id: String) throws { targetsResult.removeAll { $0.id == id } }
    /// Records the test, throwing `testError` when set.
    func testTarget(id: String) throws {
        testedTargets.append(id)
        if let testError { throw testError }
    }
    /// Returns the canned settings.
    func settings() throws -> Settings { settingsResult }
    /// Stores the new settings.
    func updateSettings(settings: Settings) throws { settingsResult = settings }
    /// Flips the enabled flag on a canned tool.
    func setToolEnabled(name: String, enabledFlag: Bool) throws {
        if let index = toolsResult.firstIndex(where: { $0.name == name }) {
            toolsResult[index].enabled = enabledFlag
        }
    }
    /// Returns the canned templates path.
    func templatesDir() -> String { templatesPath }
    /// No-op import.
    func importFolder(folder: String, dryRun: Bool) throws -> [LinkReport] { [] }
    /// Records the draft and returns the canned preview or error.
    func previewTemplate(draft: ToolDraft) throws -> String {
        previewedDrafts.append(draft)
        return try previewResult.get()
    }
    /// Records the draft and returns the canned path or error.
    func saveTemplate(draft: ToolDraft) throws -> String {
        savedDrafts.append(draft)
        return try saveResult.get()
    }
    /// Returns the canned draft or error.
    func toolDraft(name: String) throws -> ToolDraft { try toolDraftResult.get() }
    /// Records the edit and returns the canned preview or error.
    func previewTemplateEdit(original: String, draft: ToolDraft) throws -> String {
        editPreviews.append((original, draft))
        return try previewResult.get()
    }
    /// Records the edit and returns the canned path or error.
    func updateTemplate(original: String, draft: ToolDraft) throws -> String {
        updates.append((original, draft))
        return try updateResult.get()
    }
    /// Records the delete, removes the canned tool, or throws `deleteError`.
    func deleteTemplate(name: String) throws {
        if let deleteError { throw deleteError }
        deletedTools.append(name)
        toolsResult.removeAll { $0.name == name }
    }
    /// Returns the canned store name.
    func suggestStoreName(live: String) -> String { storeNameResult }
    /// Returns the canned apps or throws.
    func discoverApps() throws -> [AppCandidate] { try discoveredApps.get() }
    /// Records the query and returns the canned suggestions.
    func suggestPaths(name: String, bundleId: String?) -> [PathSuggestion] {
        suggestPathsCalls.append((name, bundleId))
        return pathSuggestions
    }
}

/// In-memory login item for view-model tests.
final class MockLoginItem: LoginItemControlling {
    /// Current registration, flipped by `setEnabled`.
    var isEnabled: Bool

    /// Starts from a known status.
    init(isEnabled: Bool) { self.isEnabled = isEnabled }

    /// Mirrors what ServiceManagement would report after a successful change.
    func setEnabled(_ enabled: Bool) throws { isEnabled = enabled }
}
