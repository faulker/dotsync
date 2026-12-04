import Foundation

/// The slice of the Rust core the UI needs, so view models can be tested with a mock.
protocol CoreClient: AnyObject, Sendable {
    /// Current engine status.
    func status() throws -> EngineStatus
    /// All known tools with install and link state.
    func tools() throws -> [ToolInfo]
    /// Open sync conflicts.
    func conflicts() throws -> [Conflict]
    /// Runs one sync pass now.
    func syncNow() throws
    /// Runs one sync pass against a single target.
    func syncTarget(id: String) throws
    /// Both sides of an open conflict as text, for a diff preview.
    func conflictVersions(targetId: String, path: String) throws -> ConflictVersions
    /// Whether Homebrew is installed.
    func brewAvailable() -> Bool
    /// Official Homebrew install command. The app opens Terminal with it.
    func installHomebrewCommand() -> String
    /// Installs a tool (or all when nil).
    func install(tool: String?, dryRun: Bool) throws -> [InstallReport]
    /// Links a tool (or all when nil).
    func link(tool: String?, dryRun: Bool) throws -> [LinkReport]
    /// Adopts existing config into the backup for a tool.
    func adopt(tool: String, force: Bool, dryRun: Bool) throws -> [LinkReport]
    /// Unlinks a tool (or all when nil).
    func unlink(tool: String?, dryRun: Bool) throws -> [LinkReport]
    /// Pauses syncing.
    func pause() throws
    /// Resumes syncing.
    func resume() throws
    /// Recent log events at or above a level.
    func recentLogs(limit: UInt64, minLevel: LogLevel) throws -> [LogEvent]
    /// Resolves one conflict.
    func resolve(targetId: String, path: String, resolution: Resolution) throws
    /// Starts watching and forwards engine events to the observer.
    func startWatching(observer: SyncObserver?) throws
    /// Stops watching.
    func stopWatching() throws
    /// Configured targets, without secrets.
    func targets() throws -> [TargetInfo]
    /// Adds or replaces an S3 target. Keys go to the Keychain via the core.
    func upsertS3Target(id: String, endpoint: String, region: String, bucket: String, prefix: String, pathStyle: Bool, accessKey: String, secretKey: String) throws
    /// Adds or replaces a folder target.
    func upsertFolderTarget(id: String, path: String) throws
    /// Removes a target and its Keychain item.
    func removeTarget(id: String) throws
    /// Checks that a target is reachable.
    func testTarget(id: String) throws
    /// Current non-secret settings.
    func settings() throws -> Settings
    /// Saves settings and rebuilds the engine.
    func updateSettings(settings: Settings) throws
    /// Enables or disables one tool.
    func setToolEnabled(name: String, enabledFlag: Bool) throws
    /// Folder that holds template TOML files.
    func templatesDir() -> String
    /// Seeds the store from an existing backup folder.
    func importFolder(folder: String, dryRun: Bool) throws -> [LinkReport]
    /// Renders a draft to template TOML without writing anything.
    func previewTemplate(draft: ToolDraft) throws -> String
    /// Validates and writes a draft as a template file. Returns the saved path.
    func saveTemplate(draft: ToolDraft) throws -> String
    /// The editable draft of an existing tool.
    func toolDraft(name: String) throws -> ToolDraft
    /// Renders an edit of tool `original` to template TOML without writing anything.
    func previewTemplateEdit(original: String, draft: ToolDraft) throws -> String
    /// Replaces tool `original` with the draft (rename moves the store and relinks). Returns the saved path.
    func updateTemplate(original: String, draft: ToolDraft) throws -> String
    /// Deletes a tool's template only; its files and store data stay.
    func deleteTemplate(name: String) throws
    /// What a template would run and link, for review before approving it.
    func templateReview(name: String) throws -> TemplateReview
    /// Approves a reviewed template on this Mac; `hash` must match the review.
    func approveTemplate(name: String, hash: String) throws
    /// Re-reads templates (no-op when unchanged). Returns names of newly arrived tools.
    func reloadTemplates() throws -> [String]
    /// What setting up a tool needs decided (local configs that differ from synced ones).
    func setupPlan(name: String) throws -> SetupPlan
    /// Enables, installs and links an approved tool; `keepLocal` picks the side where both differ.
    func setupTool(name: String, keepLocal: Bool) throws -> [LinkReport]
    /// Runs a tool's setup script now (again, if it already ran) and records it.
    func runSetupScript(name: String) throws -> LinkReport
    /// Switches a tool on this Mac to a config profile, creating it from `source` when needed.
    func setToolProfile(name: String, profile: String, source: ProfileSource) throws -> [LinkReport]
    /// Looks for newer GitHub releases of tools installed from one (hits the network).
    func checkUpdates() throws -> [UpdateInfo]
    /// Installs the latest GitHub release of a tool.
    func updateTool(name: String) throws -> InstallReport
    /// Suggests a store-relative name for a live path.
    func suggestStoreName(live: String) -> String
    /// Lists installed apps that could become templates.
    func discoverApps() throws -> [AppCandidate]
    /// Suggests config paths for an app by name and optional bundle id.
    func suggestPaths(name: String, bundleId: String?) -> [PathSuggestion]
}

/// Production client wrapping the UniFFI `Dotsync` object.
final class LiveCoreClient: CoreClient, @unchecked Sendable {
    private let core: Dotsync

    /// Opens the core. Root is nil (real home) unless `DOTSYNC_ROOT` is set.
    init() throws {
        let root = ProcessInfo.processInfo.environment["DOTSYNC_ROOT"]
        core = try Dotsync(root: (root?.isEmpty ?? true) ? nil : root)
    }

    /// Forwards to the core.
    func status() throws -> EngineStatus { try core.status() }
    /// Forwards to the core.
    func tools() throws -> [ToolInfo] { try core.tools() }
    /// Forwards to the core.
    func conflicts() throws -> [Conflict] { try core.conflicts() }
    /// Forwards to the core.
    func syncNow() throws { try core.syncNow() }

    func syncTarget(id: String) throws { try core.syncTarget(id: id) }

    func conflictVersions(targetId: String, path: String) throws -> ConflictVersions {
        try core.conflictVersions(targetId: targetId, path: path)
    }
    /// Forwards to the core.
    func brewAvailable() -> Bool { core.brewAvailable() }
    /// Forwards to the core.
    func installHomebrewCommand() -> String { core.installHomebrewCommand() }
    /// Forwards to the core.
    func install(tool: String?, dryRun: Bool) throws -> [InstallReport] { try core.install(tool: tool, dryRun: dryRun) }
    /// Forwards to the core.
    func link(tool: String?, dryRun: Bool) throws -> [LinkReport] { try core.link(tool: tool, dryRun: dryRun) }
    /// Forwards to the core.
    func adopt(tool: String, force: Bool, dryRun: Bool) throws -> [LinkReport] {
        try core.adopt(tool: tool, force: force, dryRun: dryRun)
    }
    /// Forwards to the core.
    func unlink(tool: String?, dryRun: Bool) throws -> [LinkReport] { try core.unlink(tool: tool, dryRun: dryRun) }
    /// Forwards to the core.
    func pause() throws { try core.pause() }
    /// Forwards to the core.
    func resume() throws { try core.resume() }
    /// Forwards to the core.
    func recentLogs(limit: UInt64, minLevel: LogLevel) throws -> [LogEvent] {
        try core.recentLogs(limit: limit, minLevel: minLevel)
    }
    /// Forwards to the core.
    func resolve(targetId: String, path: String, resolution: Resolution) throws {
        try core.resolve(targetId: targetId, path: path, resolution: resolution)
    }
    /// Forwards to the core.
    func startWatching(observer: SyncObserver?) throws { try core.startWatching(observer: observer) }
    /// Forwards to the core.
    func stopWatching() throws { try core.stopWatching() }
    /// Forwards to the core.
    func targets() throws -> [TargetInfo] { try core.targets() }
    /// Forwards to the core.
    func upsertS3Target(id: String, endpoint: String, region: String, bucket: String, prefix: String, pathStyle: Bool, accessKey: String, secretKey: String) throws {
        try core.upsertS3Target(id: id, endpoint: endpoint, region: region, bucket: bucket, prefix: prefix, pathStyle: pathStyle, accessKey: accessKey, secretKey: secretKey)
    }
    /// Forwards to the core.
    func upsertFolderTarget(id: String, path: String) throws { try core.upsertFolderTarget(id: id, path: path) }
    /// Forwards to the core.
    func removeTarget(id: String) throws { try core.removeTarget(id: id) }
    /// Forwards to the core.
    func testTarget(id: String) throws { try core.testTarget(id: id) }
    /// Forwards to the core.
    func settings() throws -> Settings { try core.settings() }
    /// Forwards to the core.
    func updateSettings(settings: Settings) throws { try core.updateSettings(settings: settings) }
    /// Forwards to the core.
    func setToolEnabled(name: String, enabledFlag: Bool) throws {
        try core.setToolEnabled(name: name, enabledFlag: enabledFlag)
    }
    /// Forwards to the core.
    func templatesDir() -> String { core.templatesDir() }
    /// Forwards to the core.
    func importFolder(folder: String, dryRun: Bool) throws -> [LinkReport] {
        try core.importFolder(folder: folder, dryRun: dryRun)
    }
    /// Forwards to the core.
    func previewTemplate(draft: ToolDraft) throws -> String { try core.previewTemplate(draft: draft) }
    /// Forwards to the core.
    func saveTemplate(draft: ToolDraft) throws -> String { try core.saveTemplate(draft: draft) }
    /// Forwards to the core.
    func toolDraft(name: String) throws -> ToolDraft { try core.toolDraft(name: name) }
    /// Forwards to the core.
    func previewTemplateEdit(original: String, draft: ToolDraft) throws -> String {
        try core.previewTemplateEdit(original: original, draft: draft)
    }
    /// Forwards to the core.
    func updateTemplate(original: String, draft: ToolDraft) throws -> String {
        try core.updateTemplate(original: original, draft: draft)
    }
    /// Forwards to the core.
    func deleteTemplate(name: String) throws { try core.deleteTemplate(name: name) }

    func templateReview(name: String) throws -> TemplateReview { try core.templateReview(name: name) }

    func approveTemplate(name: String, hash: String) throws { try core.approveTemplate(name: name, hash: hash) }
    /// Forwards to the core.
    func reloadTemplates() throws -> [String] { try core.reloadTemplates() }
    /// Forwards to the core.
    func setupPlan(name: String) throws -> SetupPlan { try core.setupPlan(name: name) }
    /// Forwards to the core.
    func setupTool(name: String, keepLocal: Bool) throws -> [LinkReport] {
        try core.setupTool(name: name, keepLocal: keepLocal)
    }
    /// Forwards to the core.
    func runSetupScript(name: String) throws -> LinkReport { try core.runSetupScript(name: name) }
    /// Forwards to the core.
    func setToolProfile(name: String, profile: String, source: ProfileSource) throws -> [LinkReport] {
        try core.setToolProfile(name: name, profile: profile, source: source)
    }
    /// Forwards to the core.
    func checkUpdates() throws -> [UpdateInfo] { try core.checkUpdates() }
    /// Forwards to the core.
    func updateTool(name: String) throws -> InstallReport { try core.updateTool(name: name) }
    /// Forwards to the core.
    func suggestStoreName(live: String) -> String { core.suggestStoreName(live: live) }
    /// Forwards to the core.
    func discoverApps() throws -> [AppCandidate] { try core.discoverApps() }
    /// Forwards to the core.
    func suggestPaths(name: String, bundleId: String?) -> [PathSuggestion] {
        core.suggestPaths(name: name, bundleId: bundleId)
    }
}

/// Stand-in used when the core fails to open: every call throws the original message.
final class FailedCoreClient: CoreClient, @unchecked Sendable {
    private let error: DotsyncError

    /// Stores the failure message to rethrow from every call.
    init(message: String) { error = .Message(message: message) }

    /// Always throws.
    func status() throws -> EngineStatus { throw error }
    /// Always throws.
    func tools() throws -> [ToolInfo] { throw error }
    /// Always throws.
    func conflicts() throws -> [Conflict] { throw error }
    /// Always throws.
    func syncNow() throws { throw error }

    func syncTarget(id: String) throws { throw error }

    func conflictVersions(targetId: String, path: String) throws -> ConflictVersions { throw error }
    /// Always false.
    func brewAvailable() -> Bool { false }
    /// Empty command; the core never opened.
    func installHomebrewCommand() -> String { "" }
    /// Always throws.
    func install(tool: String?, dryRun: Bool) throws -> [InstallReport] { throw error }
    /// Always throws.
    func link(tool: String?, dryRun: Bool) throws -> [LinkReport] { throw error }
    /// Always throws.
    func adopt(tool: String, force: Bool, dryRun: Bool) throws -> [LinkReport] { throw error }
    /// Always throws.
    func unlink(tool: String?, dryRun: Bool) throws -> [LinkReport] { throw error }
    /// Always throws.
    func pause() throws { throw error }
    /// Always throws.
    func resume() throws { throw error }
    /// Always throws.
    func recentLogs(limit: UInt64, minLevel: LogLevel) throws -> [LogEvent] { throw error }
    /// Always throws.
    func resolve(targetId: String, path: String, resolution: Resolution) throws { throw error }
    /// Always throws.
    func startWatching(observer: SyncObserver?) throws { throw error }
    /// Always throws.
    func stopWatching() throws { throw error }
    /// Always throws.
    func targets() throws -> [TargetInfo] { throw error }
    /// Always throws.
    func upsertS3Target(id: String, endpoint: String, region: String, bucket: String, prefix: String, pathStyle: Bool, accessKey: String, secretKey: String) throws { throw error }
    /// Always throws.
    func upsertFolderTarget(id: String, path: String) throws { throw error }
    /// Always throws.
    func removeTarget(id: String) throws { throw error }
    /// Always throws.
    func testTarget(id: String) throws { throw error }
    /// Always throws.
    func settings() throws -> Settings { throw error }
    /// Always throws.
    func updateSettings(settings: Settings) throws { throw error }
    /// Always throws.
    func setToolEnabled(name: String, enabledFlag: Bool) throws { throw error }
    /// Empty path; the core never opened.
    func templatesDir() -> String { "" }
    /// Always throws.
    func importFolder(folder: String, dryRun: Bool) throws -> [LinkReport] { throw error }
    /// Always throws.
    func previewTemplate(draft: ToolDraft) throws -> String { throw error }
    /// Always throws.
    func saveTemplate(draft: ToolDraft) throws -> String { throw error }
    /// Always throws.
    func toolDraft(name: String) throws -> ToolDraft { throw error }
    /// Always throws.
    func previewTemplateEdit(original: String, draft: ToolDraft) throws -> String { throw error }
    /// Always throws.
    func updateTemplate(original: String, draft: ToolDraft) throws -> String { throw error }
    /// Always throws.
    func deleteTemplate(name: String) throws { throw error }

    func templateReview(name: String) throws -> TemplateReview { throw error }

    func approveTemplate(name: String, hash: String) throws { throw error }
    /// Always throws.
    func reloadTemplates() throws -> [String] { throw error }
    /// Always throws.
    func setupPlan(name: String) throws -> SetupPlan { throw error }
    /// Always throws.
    func setupTool(name: String, keepLocal: Bool) throws -> [LinkReport] { throw error }
    /// Always throws.
    func runSetupScript(name: String) throws -> LinkReport { throw error }
    func setToolProfile(name: String, profile: String, source: ProfileSource) throws -> [LinkReport] { throw error }
    /// Always throws.
    func checkUpdates() throws -> [UpdateInfo] { throw error }
    /// Always throws.
    func updateTool(name: String) throws -> InstallReport { throw error }
    /// Empty name; the core never opened.
    func suggestStoreName(live: String) -> String { "" }
    /// Always throws.
    func discoverApps() throws -> [AppCandidate] { throw error }
    /// Empty list; the core never opened.
    func suggestPaths(name: String, bundleId: String?) -> [PathSuggestion] { [] }
}
