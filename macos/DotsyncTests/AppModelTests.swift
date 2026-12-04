import XCTest
@testable import Dotsync

/// Tests for AppModel against a mock core.
@MainActor
final class AppModelTests: XCTestCase {
    /// Builds a minimal tool record.
    private func tool(_ name: String, installed: Bool = true, status: String = "missing_store") -> ToolInfo {
        ToolInfo(
            name: name,
            description: "",
            category: "",
            approved: true,
            storeFolder: name,
            enabled: true,
            installed: installed,
            installMethod: "brew_cask",
            entries: [EntryInfo(live: "/tmp/\(name)", store: "config", strategy: "link", status: status)],
            hasSetup: false
        )
    }

    /// An update check offers Update on the tool, is throttled, and a
    /// successful update clears it.
    func testUpdateCheckOffersUpdate() async {
        let mock = MockCoreClient()
        mock.toolsResult = [tool("rg", status: "linked")]
        mock.checkUpdatesResult = .success([UpdateInfo(tool: "rg", installed: "v1", latest: "v2", error: "")])
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        let start = Date()
        await model.checkForUpdates(now: start)
        XCTAssertEqual(model.actions(for: model.tools[0]), [.update])
        await model.checkForUpdates(now: start.addingTimeInterval(60))
        XCTAssertEqual(mock.checkUpdatesCalls, 1, "throttled")
        await model.checkForUpdates(force: true, now: start.addingTimeInterval(60))
        XCTAssertEqual(mock.checkUpdatesCalls, 2)
        await model.run(.update, on: "rg")
        XCTAssertEqual(mock.updateToolCalls, ["rg"])
        XCTAssertTrue(model.actions(for: model.tools[0]).isEmpty)
    }

    /// A failed update or update check shows the error.
    func testUpdateFailuresShowError() async {
        let mock = MockCoreClient()
        mock.toolsResult = [tool("rg", status: "linked")]
        mock.checkUpdatesResult = .success([UpdateInfo(tool: "rg", installed: "", latest: "", error: "rate limited")])
        mock.updateToolOutcome = "failed"
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        await model.checkForUpdates()
        XCTAssertEqual(model.lastError, "rg: rate limited")
        XCTAssertTrue(model.actions(for: model.tools[0]).isEmpty)
        await model.updateTool("rg")
        XCTAssertEqual(model.lastError, "boom")
    }

    /// Run setup forwards to the core.
    func testRunSetupScript() async {
        let mock = MockCoreClient()
        mock.toolsResult = [tool("zsh")]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.runSetupScript("zsh")
        XCTAssertEqual(mock.setupScriptCalls, ["zsh"])
        XCTAssertNil(model.lastError)
    }

    /// An engine status with the given state and conflict count.
    private func engine(_ state: EngineState, conflicts: UInt64 = 0) -> EngineStatus {
        EngineStatus(state: state, lastSyncUnix: 5, perTarget: [], conflictCount: conflicts)
    }

    /// refresh() publishes status and tools from the core.
    func testRefreshPublishesStatusAndTools() async {
        let mock = MockCoreClient()
        mock.statusResult = .success(engine(.syncing))
        mock.toolsResult = [tool("git"), tool("zsh")]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        XCTAssertEqual(model.tools.map(\.name), ["git", "zsh"])
        XCTAssertEqual(model.status?.lastSyncUnix, 5)
        XCTAssertEqual(model.statusText, "Syncing...")
        XCTAssertNil(model.lastError)
    }

    /// A failing core call surfaces in lastError.
    func testRefreshFailureSetsLastError() async {
        let mock = MockCoreClient()
        mock.statusResult = .failure(DotsyncError.Message(message: "boom"))
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        XCTAssertEqual(model.lastError, "boom")
    }

    /// syncNow() calls the core once.
    func testSyncNowCallsCore() async {
        let mock = MockCoreClient()
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.syncNow()
        XCTAssertEqual(mock.syncNowCalls, 1)
        XCTAssertNil(model.lastError)
    }

    /// syncNow() errors surface in lastError.
    func testSyncNowErrorSurfaces() async {
        let mock = MockCoreClient()
        mock.syncError = DotsyncError.Message(message: "no target")
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.syncNow()
        XCTAssertEqual(model.lastError, "no target")
    }

    /// The menu bar symbol follows idle, syncing, error, paused, and conflicts.
    func testIconNameFollowsStatus() async {
        let mock = MockCoreClient()
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))

        mock.statusResult = .success(engine(.idle))
        await model.refresh()
        XCTAssertEqual(model.iconName, "checkmark.circle")

        mock.statusResult = .success(engine(.syncing))
        await model.refresh()
        XCTAssertEqual(model.iconName, "arrow.triangle.2.circlepath")

        mock.statusResult = .success(engine(.error(message: "disk full")))
        await model.refresh()
        XCTAssertEqual(model.iconName, "exclamationmark.circle")

        mock.statusResult = .success(engine(.paused))
        await model.refresh()
        XCTAssertEqual(model.iconName, "pause.circle")

        mock.statusResult = .success(engine(.idle, conflicts: 2))
        await model.refresh()
        XCTAssertEqual(model.iconName, "exclamationmark.triangle")
        XCTAssertEqual(model.statusText, "2 conflicts")
    }

    /// Install, link, and adopt each update the tool row from the core.
    func testToolActionsUpdateState() async {
        let mock = MockCoreClient()
        mock.toolsResult = [
            tool("zed", installed: false, status: "missing_live"),
            tool("ghostty", installed: true, status: "missing_store"),
            tool("zsh", installed: true, status: "missing_store"),
        ]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))

        await model.installTool("zed")
        XCTAssertEqual(model.tools.first { $0.name == "zed" }?.installed, true)

        await model.linkTool("ghostty")
        XCTAssertEqual(model.tools.first { $0.name == "ghostty" }?.entries.first?.status, "linked")

        await model.adoptTool("zsh")
        XCTAssertEqual(model.tools.first { $0.name == "zsh" }?.entries.first?.status, "linked")
        XCTAssertEqual(mock.installCalls, ["zed"])
        XCTAssertEqual(mock.linkCalls, ["ghostty"])
        XCTAssertEqual(mock.adoptCalls, ["zsh"])
    }

    /// The Homebrew banner is shown only when brew is missing.
    func testHomebrewBannerOnlyWhenMissing() {
        let mock = MockCoreClient()
        mock.brewIsAvailable = false
        let missing = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        XCTAssertTrue(missing.showsHomebrewBanner)

        mock.brewIsAvailable = true
        let present = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        XCTAssertFalse(present.showsHomebrewBanner)
    }

    /// deleteTool() deletes through the core and refreshes the list.
    func testDeleteToolCallsCoreAndRefreshes() async {
        let mock = MockCoreClient()
        mock.toolsResult = [tool("zed"), tool("zsh")]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        await model.deleteTool("zed")
        XCTAssertEqual(mock.deletedTools, ["zed"])
        XCTAssertEqual(model.tools.map(\.name), ["zsh"])
        XCTAssertNil(model.lastError)
    }

    /// deleteTool() errors surface in lastError.
    func testDeleteToolErrorSurfaces() async {
        let mock = MockCoreClient()
        mock.deleteError = DotsyncError.Message(message: "no template")
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.deleteTool("zed")
        XCTAssertEqual(model.lastError, "no template")
    }
}

/// Settings, logs, conflicts, and the login toggle.
@MainActor
final class SettingsModelTests: XCTestCase {
    /// A conflict the tests can resolve.
    private func conflict(path: String = "zed/config") -> Conflict {
        Conflict(
            targetId: "drive",
            path: path,
            localHash: "local",
            remoteHash: "remote",
            localSize: 10,
            remoteSize: 20,
            remoteMachine: "other-mac",
            remoteModified: 50,
            localModified: 40,
            detectedAt: 60
        )
    }

    /// Saving an S3 target passes the secret through the core and nowhere else.
    func testSaveS3WritesSecretThroughCore() async {
        let mock = MockCoreClient()
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.saveS3(
            id: "r2",
            endpoint: "https://example.r2.cloudflarestorage.com",
            region: "auto",
            bucket: "dots",
            prefix: "mac",
            pathStyle: true,
            accessKey: "access",
            secretKey: "secret"
        )
        XCTAssertEqual(mock.s3Saves.count, 1)
        XCTAssertEqual(mock.s3Saves[0].secretKey, "secret")
        XCTAssertEqual(mock.s3Saves[0].accessKey, "access")
        XCTAssertEqual(model.targets.map(\.id), ["r2"])
        XCTAssertTrue(model.targets[0].hasSecret)
        XCTAssertNil(model.lastError)
    }

    /// An adopt that returns an error row surfaces the path and reason, and still refreshes.
    func testAdoptToolErrorRowSurfaces() async {
        let mock = MockCoreClient()
        mock.adoptReports = { _ in
            [LinkReport(tool: "zed", live: "/u/.config/zed", action: "error", detail: "live is a symlink to /gone, which does not exist")]
        }
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.adoptTool("zed")
        XCTAssertEqual(model.lastError, "/u/.config/zed: live is a symlink to /gone, which does not exist")
        XCTAssertNil(model.busyTool)
    }

    /// An adopt with only clean rows leaves no error.
    func testAdoptToolCleanRows() async {
        let mock = MockCoreClient()
        mock.adoptReports = { _ in [LinkReport(tool: "zed", live: "/u/.config/zed", action: "adopted", detail: "")] }
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.adoptTool("zed")
        XCTAssertNil(model.lastError)
    }

    /// A successful connection test records the target and a success message.
    func testConnectionSuccess() async {
        let mock = MockCoreClient()
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.testConnection(id: "r2")
        XCTAssertEqual(mock.testedTargets, ["r2"])
        XCTAssertEqual(model.connectionTargetId, "r2")
        XCTAssertEqual(model.connectionOk, true)
        XCTAssertEqual(model.connectionMessage, "Connected")
    }

    /// A failed connection test surfaces the core's message.
    func testConnectionFailure() async {
        let mock = MockCoreClient()
        mock.testError = DotsyncError.Message(message: "refused")
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.testConnection(id: "r2")
        XCTAssertEqual(model.connectionTargetId, "r2")
        XCTAssertEqual(model.connectionOk, false)
        XCTAssertEqual(model.connectionMessage, "refused")
    }

    /// The level filter is passed to the core and the returned events are published.
    func testLogLevelFilter() async {
        let mock = MockCoreClient()
        mock.logsResult = [LogEvent(tsUnix: 9, level: .warn, target: "drive", message: "paused file", path: "zed/config")]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.setLogLevel(.warn)
        XCTAssertEqual(mock.lastLogLevel, .warn)
        XCTAssertEqual(model.logs.map(\.message), ["paused file"])
        XCTAssertEqual(model.logLevel, .warn)
    }

    /// Each resolution is sent to the core and clears that conflict.
    func testConflictResolutions() async {
        let mock = MockCoreClient()
        mock.conflictsResult = [conflict()]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        XCTAssertEqual(model.conflicts.count, 1)

        await model.resolve(conflict(), resolution: .keepLocal)
        await model.resolve(conflict(path: "ghostty/config"), resolution: .keepRemote)
        await model.resolve(conflict(path: "zsh/zshrc"), resolution: .keepBoth)

        XCTAssertEqual(mock.resolutions.map(\.resolution), [.keepLocal, .keepRemote, .keepBoth])
        XCTAssertEqual(mock.resolutions.map(\.path), ["zed/config", "ghostty/config", "zsh/zshrc"])
        XCTAssertTrue(model.conflicts.isEmpty)
    }

    /// The login toggle reads and writes the controller, not ServiceManagement.
    func testLoginToggleReflectsController() {
        let login = MockLoginItem(isEnabled: false)
        let model = AppModel(client: MockCoreClient(), login: login)
        XCTAssertFalse(model.launchAtLogin)

        model.setLaunchAtLogin(true)
        XCTAssertTrue(model.launchAtLogin)
        XCTAssertTrue(login.isEnabled)

        login.isEnabled = false
        model.refreshLoginStatus()
        XCTAssertFalse(model.launchAtLogin)
    }

    /// Conflicts group under the tool owning their store folder, and a group resolves together.
    func testConflictGroupsAndResolveAll() async {
        let mock = MockCoreClient()
        mock.toolsResult = [ToolInfo(name: "zed-work", description: "", category: "", approved: true, storeFolder: "zed-w", enabled: true,
                                     installed: true, installMethod: "none", entries: [], hasSetup: false)]
        mock.conflictsResult = [conflict(path: "zed-w/b.json"), conflict(path: "zed-w/a.json"), conflict(path: "loose")]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        let groups = model.conflictGroups
        XCTAssertEqual(groups.map(\.title), ["Other", "zed-work"])
        XCTAssertEqual(groups[1].conflicts.map(\.path), ["zed-w/a.json", "zed-w/b.json"])
        XCTAssertEqual(AppModel.fileName(of: "zed-w/sub/a.json"), "sub/a.json")

        await model.resolveAll(groups[1], resolution: .keepLocal)
        XCTAssertEqual(mock.resolutions.map(\.path), ["zed-w/a.json", "zed-w/b.json"])
        XCTAssertTrue(mock.resolutions.allSatisfy { $0.resolution == .keepLocal })
    }

    /// The diff preview asks the core for both versions of the chosen conflict.
    func testConflictVersions() async {
        let mock = MockCoreClient()
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        let versions = await model.conflictVersions(conflict())
        XCTAssertEqual(versions?.remote, "a\nc")
        XCTAssertEqual(mock.versionsCalls, ["zed/config"])
    }

    /// Saving a target reports success so the card can collapse.
    func testSaveFolderReturnsResult() async {
        let mock = MockCoreClient()
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        let ok = await model.saveFolder(id: "drive", path: "~/Drive")
        XCTAssertTrue(ok)
        XCTAssertEqual(model.folderTarget?.id, "drive")
        XCTAssertNil(model.s3Target)
        XCTAssertFalse(model.showsSyncAll)
    }
}

/// Popover rules: which tool buttons show and per-target sync.
@MainActor
final class PopoverModelTests: XCTestCase {
    /// A tool whose entries have the given statuses.
    private func tool(_ statuses: [String], installed: Bool = true, approved: Bool = true, enabled: Bool = true) -> ToolInfo {
        ToolInfo(name: "t", description: "", category: "", approved: approved, storeFolder: "t", enabled: enabled, installed: installed,
                 installMethod: "brew_cask",
                 entries: statuses.map { EntryInfo(live: "/tmp/x", store: "x", strategy: "link", status: $0) },
                 hasSetup: false)
    }

    /// Linked or copied tools show no buttons; each status maps to the right action.
    func testActionsFollowEntryStatus() {
        let model = AppModel(client: MockCoreClient(), login: MockLoginItem(isEnabled: false))
        XCTAssertEqual(model.actions(for: tool(["linked", "copied"])), [])
        XCTAssertEqual(model.actions(for: tool(["missing_store"])), [.adopt])
        XCTAssertEqual(model.actions(for: tool(["conflict"])), [.adopt, .useSynced])
        XCTAssertEqual(model.actions(for: tool(["linked", "missing_live"])), [.useSynced])
        XCTAssertEqual(model.actions(for: tool(["wrong_target"])), [.useSynced])
        XCTAssertEqual(model.actions(for: tool(["stale"])), [.useSynced])
        XCTAssertEqual(model.actions(for: tool(["drifted"])), [])
        XCTAssertEqual(model.actions(for: tool(["linked"], installed: false)), [.install])
        XCTAssertEqual(model.actions(for: tool(["missing_store"], installed: false, approved: false)), [.review])
        XCTAssertEqual(model.actions(for: tool(["missing_live"], approved: false, enabled: false)), [.setup])
        XCTAssertEqual(model.actions(for: tool(["missing_live"], enabled: false)), [.setup])
    }

    /// refresh() reloads templates first, so tools synced from another Mac appear.
    func testRefreshReloadsTemplates() async {
        let mock = MockCoreClient()
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        XCTAssertEqual(mock.reloadCalls, 1)
    }

    /// Setting up an unapproved tool opens its review; approving continues the setup.
    func testSetupReviewsThenSetsUp() async {
        let mock = MockCoreClient()
        mock.toolsResult = [tool(["missing_live"], approved: false, enabled: false)]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        await model.run(.setup, on: "t")
        XCTAssertEqual(model.reviewRequest, "t")
        XCTAssertTrue(mock.setupCalls.isEmpty)
        let review = await model.review("t")
        _ = await model.approve(review!)
        XCTAssertEqual(mock.setupCalls.map(\.name), ["t"])
        XCTAssertEqual(mock.setupCalls.first?.keepLocal, false)
        XCTAssertNil(model.pendingSetup)
        XCTAssertTrue(model.tools[0].enabled)
    }

    /// A differing local config asks first; the answer goes to the core, and Cancel does nothing.
    func testSetupAsksWhenLocalConfigDiffers() async {
        let mock = MockCoreClient()
        mock.toolsResult = [tool(["conflict"], enabled: false)]
        mock.setupPlanResult = SetupPlan(tool: "t", installed: true,
                                         choices: [EntryInfo(live: "/tmp/x", store: "x", strategy: "link", status: "conflict")])
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()

        await model.setupTool("t")
        XCTAssertEqual(model.setupChoice?.tool, "t")
        XCTAssertTrue(mock.setupCalls.isEmpty)
        await model.resolveSetupChoice(keepLocal: nil)
        XCTAssertNil(model.setupChoice)
        XCTAssertTrue(mock.setupCalls.isEmpty)

        await model.setupTool("t")
        await model.resolveSetupChoice(keepLocal: true)
        XCTAssertEqual(mock.setupCalls.map(\.keepLocal), [true])
    }

    /// Review loads what the template would do; approving with that hash marks it approved.
    func testReviewAndApprove() async {
        let mock = MockCoreClient()
        mock.toolsResult = [tool(["missing_store"], approved: false)]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        model.requestReview("t")
        XCTAssertEqual(model.reviewRequest, "t")
        let review = await model.review("t")
        XCTAssertEqual(review?.livePaths, ["~/.trc"])
        XCTAssertNil(model.reviewRequest, "loading the review consumes the request")
        let ok = await model.approve(review!)
        XCTAssertTrue(ok)
        XCTAssertEqual(mock.approvals.map(\.hash), ["h-t"])
        XCTAssertTrue(model.tools[0].approved)
        XCTAssertEqual(model.actions(for: model.tools[0]), [.adopt])
    }

    /// Per-target sync calls the core for just that target; Sync all shows with two targets.
    func testSyncTargetAndSyncAll() async {
        let mock = MockCoreClient()
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        _ = await model.saveFolder(id: "drive", path: "~/Drive")
        _ = await model.saveS3(id: "r2", endpoint: "e", region: "auto", bucket: "b", prefix: "", pathStyle: true,
                               accessKey: "a", secretKey: "s")
        await model.refresh()
        XCTAssertTrue(model.showsSyncAll)
        await model.syncTarget("r2")
        XCTAssertEqual(mock.syncTargetCalls, ["r2"])
        XCTAssertEqual(mock.syncNowCalls, 0)
    }

    /// One conflict reads as singular.
    func testSingleConflictText() async {
        let mock = MockCoreClient()
        mock.statusResult = .success(EngineStatus(state: .idle, lastSyncUnix: 1, perTarget: [], conflictCount: 1))
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        XCTAssertEqual(model.statusText, "1 conflict")
    }

    /// The menu bar shows the brand mark only when idle and clean.
    func testBrandIconOnlyWhenIdle() async {
        let mock = MockCoreClient()
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        mock.statusResult = .success(EngineStatus(state: .idle, lastSyncUnix: 1, perTarget: [], conflictCount: 0))
        await model.refresh()
        XCTAssertTrue(model.usesBrandIcon)
        mock.statusResult = .success(EngineStatus(state: .paused, lastSyncUnix: 1, perTarget: [], conflictCount: 0))
        await model.refresh()
        XCTAssertFalse(model.usesBrandIcon)
    }

    /// Setting up a tool with several profiles asks which one first; the pick
    /// is switched to (as synced) and setup continues. Cancel does nothing.
    func testSetupAsksForProfile() async {
        let mock = MockCoreClient()
        var t = tool(["missing_live"], enabled: false)
        t.profile = "default"
        t.profiles = ["default", "work"]
        mock.toolsResult = [t]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()

        await model.setupTool("t")
        XCTAssertEqual(model.profileChoice?.name, "t")
        await model.resolveProfileChoice(nil)
        XCTAssertNil(model.profileChoice)
        XCTAssertTrue(mock.setupCalls.isEmpty)

        await model.setupTool("t")
        await model.resolveProfileChoice("work")
        XCTAssertEqual(mock.profileCalls.map(\.profile), ["work"])
        XCTAssertEqual(mock.profileCalls.first?.source, .synced)
        XCTAssertEqual(mock.setupCalls.map(\.name), ["t"])
        XCTAssertNil(model.profileChoice)
    }

    /// A tool with one profile sets up without asking.
    func testSetupWithOneProfileDoesNotAsk() async {
        let mock = MockCoreClient()
        mock.toolsResult = [tool(["missing_live"], enabled: false)]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        await model.setupTool("t")
        XCTAssertNil(model.profileChoice)
        XCTAssertEqual(mock.setupCalls.map(\.name), ["t"])
    }

    /// Creating a profile passes the name and source to the core.
    func testSetToolProfile() async {
        let mock = MockCoreClient()
        mock.toolsResult = [tool(["linked"])]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        await model.setToolProfile("t", profile: "work", source: .clone(from: "default"))
        XCTAssertEqual(mock.profileCalls.first?.source, .clone(from: "default"))
        XCTAssertEqual(model.tools[0].profile, "work")
    }

    /// The activity line: who changed the files, whether they synced, and the profile when there are several.
    func testActivityText() {
        let now = Date(timeIntervalSince1970: 1_000_000)
        var t = tool(["linked"])
        XCTAssertNil(AppModel.activityText(t, now: now))

        t.lastChangedUnix = 1_000_000 - 7200
        t.lastChangedBy = "studio"
        t.lastSyncedUnix = 1_000_000 - 3600
        let remote = AppModel.activityText(t, now: now)!
        XCTAssertTrue(remote.hasPrefix("Changed "), remote)
        XCTAssertTrue(remote.contains(" on studio · synced "), remote)

        t.lastChangedHere = true
        t.lastChangedUnix = 1_000_000 - 30
        XCTAssertEqual(AppModel.activityText(t, now: now), "Changed just now on this Mac · not synced yet")

        t.profile = "work"
        t.profiles = ["default", "work"]
        XCTAssertTrue(AppModel.activityText(t, now: now)!.hasPrefix("Profile: work · Changed just now"))
    }

    /// Conflicts in a profile's folder are grouped under the tool and profile.
    func testConflictGroupsNameProfileFolders() async {
        let mock = MockCoreClient()
        mock.toolsResult = [tool(["linked"])]
        mock.conflictsResult = [Conflict(targetId: "drive", path: "t@work/a.json", localHash: "l", remoteHash: "r",
                                         localSize: 1, remoteSize: 1, remoteMachine: "other", remoteModified: 1,
                                         localModified: 1, detectedAt: 1)]
        let model = AppModel(client: mock, login: MockLoginItem(isEnabled: false))
        await model.refresh()
        XCTAssertEqual(model.conflictGroups.map(\.title), ["t (work)"])
    }
}

/// Minutes conversion and the conflict line diff.
final class HelperTests: XCTestCase {
    /// Search matches names case-insensitively and combines with the enabled filter.
    func testToolFilter() {
        func tool(_ name: String, enabled: Bool, category: String = "") -> ToolInfo {
            ToolInfo(name: name, description: "", category: category, approved: true, storeFolder: name, enabled: enabled,
                     installed: true, installMethod: "none", entries: [], hasSetup: false)
        }
        let tools = [tool("zed-work", enabled: true), tool("Zed-personal", enabled: false), tool("git", enabled: true)]
        XCTAssertEqual(ToolFilter.all.apply(tools, query: "").map(\.name), ["zed-work", "Zed-personal", "git"])
        XCTAssertEqual(ToolFilter.all.apply(tools, query: " zed ").map(\.name), ["zed-work", "Zed-personal"])
        XCTAssertEqual(ToolFilter.enabled.apply(tools, query: "").map(\.name), ["zed-work", "git"])
        XCTAssertEqual(ToolFilter.disabled.apply(tools, query: "").map(\.name), ["Zed-personal"])
        XCTAssertEqual(ToolFilter.enabled.apply(tools, query: "ZED").map(\.name), ["zed-work"])
        XCTAssertTrue(ToolFilter.disabled.apply(tools, query: "git").isEmpty)
        let shell = [tool("zsh", enabled: true, category: "Shell"), tool("zed", enabled: true, category: "Editors")]
        XCTAssertEqual(ToolFilter.all.apply(shell, query: "shell").map(\.name), ["zsh"])
    }

    /// Groups sort A to Z with uncategorized last, merge case-insensitively and keep tool order.
    func testToolGroups() {
        func tool(_ name: String, _ category: String) -> ToolInfo {
            ToolInfo(name: name, description: "", category: category, approved: true, storeFolder: name, enabled: true,
                     installed: true, installMethod: "none", entries: [], hasSetup: false)
        }
        let tools = [tool("numi", ""), tool("zsh", "Shell"), tool("zed", "Editors"), tool("fish", "shell"), tool("vim", "Editors")]
        let groups = ToolGroup.make(tools)
        XCTAssertEqual(groups.map(\.title), ["Editors", "Shell", "Other"])
        XCTAssertEqual(groups.map { $0.tools.map(\.name) }, [["zed", "vim"], ["zsh", "fish"], ["numi"]])
        XCTAssertEqual(ToolGroup.categories(tools), ["Editors", "Shell"])
        XCTAssertTrue(ToolGroup.hasCategories(tools))
        XCTAssertFalse(ToolGroup.hasCategories([tool("numi", " ")]))
        XCTAssertEqual(ToolGroup.make([]), [])
    }

    /// Minutes round up for display and must be whole and at least 1 on save.
    func testPollIntervalMinutes() {
        XCTAssertEqual(PollInterval.minutesText(seconds: 300), "5")
        XCTAssertEqual(PollInterval.minutesText(seconds: 90), "2")
        XCTAssertEqual(PollInterval.minutesText(seconds: 10), "1")
        XCTAssertEqual(PollInterval.seconds(minutesText: " 15 "), 900)
        XCTAssertNil(PollInterval.seconds(minutesText: "0"))
        XCTAssertNil(PollInterval.seconds(minutesText: "1.5"))
    }

    /// Changed lines show as a removal then an addition; others stay put.
    func testLineDiff() {
        let rows = LineDiff.lines(old: "a\nb\nc", new: "a\nB\nc\nd")
        XCTAssertEqual(rows.map(\.prefix).joined(), "  - +   + ")
        XCTAssertEqual(rows.map(\.text), ["a", "b", "B", "c", "d"])
        XCTAssertEqual(LineDiff.lines(old: "", new: "x"), [LineDiff.Row(kind: .added, text: "x")])
        XCTAssertTrue(LineDiff.lines(old: "", new: "").isEmpty)
    }
}
