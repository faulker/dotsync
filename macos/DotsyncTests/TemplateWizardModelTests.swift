import XCTest
@testable import Dotsync

/// Tests for TemplateWizardModel against a mock core.
@MainActor
final class TemplateWizardModelTests: XCTestCase {
    private var refreshes = 0

    /// Builds a model over the mock with a fixed fake home.
    private func makeModel(_ mock: MockCoreClient) -> TemplateWizardModel {
        refreshes = 0
        return TemplateWizardModel(client: mock, homeDirectory: "/Users/tester") { [weak self] in
            self?.refreshes += 1
        }
    }

    /// A discovered app candidate.
    private func candidate() -> AppCandidate {
        AppCandidate(name: "zed", displayName: "Zed Editor", bundleId: "dev.zed.Zed", source: .brewCask,
                     install: .brewCask(name: "zed"), check: .app(app: "/Applications/Zed.app"))
    }

    /// Moves a model with a valid name to the review step and waits for the preview.
    private func gotoReview(_ model: TemplateWizardModel) async {
        model.name = "zed"
        model.next(); model.next(); model.next()
        await model.settle()
    }

    /// Like `gotoReview`, but with one config file so there is something to adopt.
    private func gotoReviewWithFile(_ model: TemplateWizardModel) async {
        model.addPath(live: "/Users/tester/.config/zed", isDirectory: true)
        await gotoReview(model)
    }

    /// Choosing a candidate prefills every field.
    func testChoosePrefills() {
        let model = makeModel(MockCoreClient())
        model.choose(candidate())
        XCTAssertEqual(model.name, "zed")
        XCTAssertEqual(model.descriptionText, "Zed Editor")
        XCTAssertEqual(model.installMethod, .brewCask)
        XCTAssertEqual(model.packageName, "zed")
        XCTAssertEqual(model.checkKind, .app)
        XCTAssertEqual(model.checkValue, "/Applications/Zed.app")
        XCTAssertEqual(model.draft.name, "zed")
        XCTAssertTrue(model.canAdvance)
    }

    /// Manual entry clears the prefill and blocks advancing until named.
    func testEnterManuallyClears() {
        let model = makeModel(MockCoreClient())
        model.choose(candidate())
        model.enterManually()
        XCTAssertEqual(model.name, "")
        XCTAssertEqual(model.installMethod, .none)
        XCTAssertEqual(model.checkKind, .none)
        XCTAssertNil(model.draft.check)
        XCTAssertFalse(model.canAdvance)
    }

    /// A discover failure becomes a message and search filters candidates.
    func testLoadCandidatesErrorAndFilter() async {
        let mock = MockCoreClient()
        mock.discoveredApps = .failure(DotsyncError.Message(message: "no brew"))
        let model = makeModel(mock)
        await model.loadCandidates()
        XCTAssertEqual(model.discoverError, "no brew")
        mock.discoveredApps = .success([candidate()])
        await model.loadCandidates()
        XCTAssertNil(model.discoverError)
        model.search = "editor"
        XCTAssertEqual(model.filteredCandidates.count, 1)
        model.search = "nope"
        XCTAssertTrue(model.filteredCandidates.isEmpty)
    }

    /// Added paths get ~ conversion, unique store names, and can be removed.
    func testAddAndRemoveEntries() {
        let mock = MockCoreClient()
        mock.storeNameResult = "settings"
        let model = makeModel(mock)
        model.addPath(live: "/Users/tester/.config/zed/settings", isDirectory: false)
        model.addPath(live: "/Users/tester/.zedrc/settings", isDirectory: true)
        model.addPath(live: "/opt/other/settings", isDirectory: false)
        XCTAssertEqual(model.entries.map(\.live), ["~/.config/zed/settings", "~/.zedrc/settings", "/opt/other/settings"])
        XCTAssertEqual(model.entries.map(\.store), ["settings", "settings-2", "settings-3"])
        XCTAssertEqual(model.entries[1].kind, .dir)
        model.removeEntry(at: 1)
        XCTAssertEqual(model.entries.count, 2)
        model.setStrategy(.copy, at: 0)
        model.setStore("zed/main", at: 0)
        XCTAssertEqual(model.entries[0].store, "zed/main")
    }

    /// Toggling a suggestion adds then removes its entry.
    func testToggleSuggestion() async {
        let mock = MockCoreClient()
        mock.pathSuggestions = [PathSuggestion(live: "/Users/tester/.zedrc", kind: .file, strategy: .copy, store: "zedrc")]
        let model = makeModel(mock)
        model.name = "zed"
        model.next(); model.next()
        await model.settle()
        XCTAssertEqual(mock.suggestPathsCalls.first?.name, "zed")
        XCTAssertEqual(model.suggestions.count, 1)
        model.toggleSuggestion(model.suggestions[0])
        XCTAssertEqual(model.entries.map(\.live), ["~/.zedrc"])
        XCTAssertEqual(model.entries[0].strategy, .copy)
        model.toggleSuggestion(model.suggestions[0])
        XCTAssertTrue(model.entries.isEmpty)
        XCTAssertTrue(model.selectedSuggestions.isEmpty)
    }

    /// A preview error leaves canSave false and save does nothing.
    func testPreviewErrorBlocksSave() async {
        let mock = MockCoreClient()
        mock.previewResult = .failure(DotsyncError.Message(message: "bad store"))
        let model = makeModel(mock)
        await gotoReview(model)
        XCTAssertEqual(model.previewError, "bad store")
        XCTAssertFalse(model.canSave)
        await model.save()
        XCTAssertTrue(mock.savedDrafts.isEmpty)
    }

    /// Editing on the review step re-runs the preview.
    func testEditOnReviewRefreshesPreview() async {
        let mock = MockCoreClient()
        mock.previewResult = .success("toml")
        let model = makeModel(mock)
        await gotoReview(model)
        let before = mock.previewedDrafts.count
        model.descriptionText = "changed"
        await model.settle()
        XCTAssertEqual(mock.previewedDrafts.count, before + 1)
        XCTAssertEqual(mock.previewedDrafts.last?.description, "changed")
    }

    /// Save sends the draft, records the path, refreshes tools and offers adopt.
    func testSaveCallsCoreAndRefreshes() async {
        let mock = MockCoreClient()
        mock.previewResult = .success("name = \"zed\"")
        let model = makeModel(mock)
        model.choose(candidate())
        model.next(); model.next()
        await model.settle()
        model.addPath(live: "/Users/tester/.zedrc", isDirectory: false)
        model.next()
        await model.settle()
        XCTAssertTrue(model.canSave)
        await model.save()
        XCTAssertEqual(mock.savedDrafts.count, 1)
        XCTAssertEqual(mock.savedDrafts[0].name, "zed")
        XCTAssertEqual(mock.savedDrafts[0].entries.map(\.live), ["~/.zedrc"])
        XCTAssertEqual(model.savedPath, "/tmp/dotsync-templates/tool.toml")
        XCTAssertEqual(model.stage, .adoptOffer)
        XCTAssertEqual(refreshes, 1)
    }

    /// A save error keeps the wizard on review with the message.
    func testSaveErrorKeepsState() async {
        let mock = MockCoreClient()
        mock.previewResult = .success("toml")
        mock.saveResult = .failure(DotsyncError.Message(message: "exists"))
        let model = makeModel(mock)
        await gotoReview(model)
        await model.save()
        XCTAssertEqual(model.saveError, "exists")
        XCTAssertEqual(model.stage, .editing)
        XCTAssertEqual(model.step, .review)
        XCTAssertNil(model.savedPath)
        XCTAssertEqual(refreshes, 0)
    }

    /// Adopt runs a dry run first, then the real run after confirmation.
    func testAdoptDryRunThenConfirm() async {
        let mock = MockCoreClient()
        mock.previewResult = .success("toml")
        let model = makeModel(mock)
        await gotoReviewWithFile(model)
        mock.adoptReports = { _ in [Self.report("adopted")] }
        await model.save()
        XCTAssertFalse(model.canConfirmAdopt)
        await model.previewAdopt()
        XCTAssertTrue(model.adoptDryRunDone)
        XCTAssertTrue(model.canConfirmAdopt)
        await model.confirmAdopt()
        XCTAssertEqual(mock.adoptDetails.map(\.tool), ["zed", "zed"])
        XCTAssertEqual(mock.adoptDetails.map(\.dryRun), [true, false])
        XCTAssertEqual(mock.adoptDetails.map(\.force), [false, false])
        XCTAssertEqual(model.stage, .adopted)
        XCTAssertNil(model.adoptError)
        XCTAssertEqual(refreshes, 2)
        model.skipAdopt()
        XCTAssertEqual(model.stage, .done)
    }

    /// A dry run with an error row shows a message and blocks confirm.
    func testAdoptPreviewErrorBlocksConfirm() async {
        let mock = MockCoreClient()
        mock.previewResult = .success("toml")
        let model = makeModel(mock)
        await gotoReviewWithFile(model)
        mock.adoptReports = { _ in [Self.report("error", detail: "live is a symlink to /gone, which does not exist")] }
        await model.save()
        await model.previewAdopt()
        XCTAssertEqual(model.adoptFailures.count, 1)
        XCTAssertEqual(model.adoptError, "1 path can't be adopted. The reason is shown on each one below.")
        XCTAssertFalse(model.canConfirmAdopt)
    }

    /// A real adopt that reports an error keeps the wizard open with the reason.
    func testConfirmAdoptErrorKeepsWizardOpen() async {
        let mock = MockCoreClient()
        mock.previewResult = .success("toml")
        let model = makeModel(mock)
        await gotoReviewWithFile(model)
        mock.adoptReports = { dryRun in
            dryRun ? [Self.report("adopted")] : [Self.report("error", detail: "permission denied")]
        }
        await model.save()
        await model.previewAdopt()
        await model.confirmAdopt()
        XCTAssertEqual(model.stage, .adoptOffer)
        XCTAssertEqual(model.adoptError, "1 path failed to adopt. The reason is shown on each one below.")
        XCTAssertEqual(model.adoptFailures.first?.detail, "permission denied")
        XCTAssertFalse(model.canConfirmAdopt)
        XCTAssertEqual(refreshes, 2)
    }

    /// A one-row adopt report for tool "zed".
    private static func report(_ action: String, detail: String = "") -> LinkReport {
        LinkReport(tool: "zed", live: "~/.config/zed", action: action, detail: detail)
    }

    /// Skipping adopt finishes without calling adopt.
    func testSkipAdopt() async {
        let mock = MockCoreClient()
        mock.previewResult = .success("toml")
        let model = makeModel(mock)
        await gotoReview(model)
        await model.save()
        model.skipAdopt()
        XCTAssertEqual(model.stage, .done)
        XCTAssertTrue(mock.adoptCalls.isEmpty)
    }

    /// An existing tool as the core would return it for editing.
    private func existingDraft() -> ToolDraft {
        ToolDraft(name: "zed", description: "Zed Editor", category: "Editors", storeFolder: "zed-work",
                  install: .brewCask(name: "zed"),
                  check: .app(app: "/Applications/Zed.app"),
                  entries: [DraftEntry(live: "~/.zedrc", store: "zedrc", strategy: .copy, kind: .file)],
                  postInstall: ["echo one", "echo two"],
                  setupScript: "echo \"$CONFIG_PATH\"", setupEnv: [EnvVar(key: "K", value: "v")])
    }

    /// Builds an edit-mode model for the tool "zed".
    private func makeEditModel(_ mock: MockCoreClient) -> TemplateWizardModel {
        refreshes = 0
        return TemplateWizardModel(client: mock, homeDirectory: "/Users/tester", editing: "zed") { [weak self] in
            self?.refreshes += 1
        }
    }

    /// Edit mode prefills every field from the existing template.
    func testEditPrefills() {
        let mock = MockCoreClient()
        mock.toolDraftResult = .success(existingDraft())
        let model = makeEditModel(mock)
        XCTAssertTrue(model.isEditing)
        XCTAssertFalse(model.isRenamed)
        XCTAssertNil(model.loadError)
        XCTAssertEqual(model.draft, existingDraft())
        XCTAssertEqual(model.installMethod, .brewCask)
        XCTAssertEqual(model.checkKind, .app)
        XCTAssertEqual(model.category, "Editors")
        XCTAssertEqual(model.postInstallRows.map(\.command), ["echo one", "echo two"])
    }

    /// Blank post-install rows and a blank category are left out of the draft.
    func testPostInstallAndCategoryInDraft() {
        let mock = MockCoreClient()
        mock.toolDraftResult = .success(existingDraft())
        let model = makeEditModel(mock)
        model.postInstallRows.append(WizardCommandRow(command: "   "))
        model.postInstallRows.append(WizardCommandRow(command: " echo three "))
        XCTAssertEqual(model.draft.postInstall, ["echo one", "echo two", "echo three"])
        model.category = "  "
        XCTAssertNil(model.draft.category)
    }

    /// A failed load is shown instead of crashing or prefilling.
    func testEditLoadFailureSetsLoadError() {
        let mock = MockCoreClient()
        mock.toolDraftResult = .failure(DotsyncError.Message(message: "gone"))
        let model = makeEditModel(mock)
        XCTAssertEqual(model.loadError, "gone")
        XCTAssertEqual(model.name, "")
    }

    /// Existing entries tick their matching suggestions.
    func testEditTicksExistingSuggestions() async {
        let mock = MockCoreClient()
        mock.toolDraftResult = .success(existingDraft())
        mock.pathSuggestions = [PathSuggestion(live: "/Users/tester/.zedrc", kind: .file, strategy: .copy, store: "zedrc")]
        let model = makeEditModel(mock)
        model.next(); model.next()
        await model.settle()
        XCTAssertEqual(model.selectedSuggestions, ["/Users/tester/.zedrc"])
        XCTAssertEqual(model.entries.count, 1)
    }

    /// Preview and save go through the edit calls, with a rename flagged.
    func testEditPreviewAndSaveUseUpdate() async {
        let mock = MockCoreClient()
        mock.toolDraftResult = .success(existingDraft())
        mock.previewResult = .success("name = \"zed2\"")
        let model = makeEditModel(mock)
        model.name = "zed2"
        XCTAssertTrue(model.isRenamed)
        model.next(); model.next(); model.next()
        await model.settle()
        XCTAssertTrue(mock.previewedDrafts.isEmpty)
        XCTAssertEqual(mock.editPreviews.last?.original, "zed")
        XCTAssertEqual(mock.editPreviews.last?.draft.name, "zed2")
        await model.save()
        XCTAssertTrue(mock.savedDrafts.isEmpty)
        XCTAssertEqual(mock.updates.map(\.original), ["zed"])
        XCTAssertEqual(model.stage, .adoptOffer)
        XCTAssertEqual(refreshes, 1)
    }

    /// Changing the store folder on an edit is flagged so the view can warn about the move.
    func testEditStoreFolderChangeFlagsMove() {
        let mock = MockCoreClient()
        mock.toolDraftResult = .success(existingDraft())
        let model = makeEditModel(mock)
        XCTAssertEqual(model.storeFolder, "zed-work")
        XCTAssertFalse(model.movesStoreFolder)
        model.storeFolder = "zed-personal"
        XCTAssertTrue(model.movesStoreFolder)
        XCTAssertEqual(model.draft.storeFolder, "zed-personal")
        model.storeFolder = "  "
        XCTAssertNil(model.draft.storeFolder)
        XCTAssertTrue(model.movesStoreFolder, "blank falls back to the tool name, a different folder")
    }

    /// A tool with no files offers Finish instead of adopt, and never calls adopt.
    func testNoFilesMeansNothingToAdopt() async {
        let mock = MockCoreClient()
        mock.previewResult = .success("toml")
        let model = makeModel(mock)
        await gotoReview(model)
        await model.save()
        XCTAssertEqual(model.stage, .adoptOffer)
        XCTAssertTrue(model.nothingToAdopt)
        XCTAssertFalse(model.canConfirmAdopt)
        model.skipAdopt()
        XCTAssertEqual(model.stage, .done)
        XCTAssertTrue(mock.adoptCalls.isEmpty)
    }

    /// A dry run where everything is already in place counts as nothing to adopt.
    func testDryRunWithNothingToMoveMeansNothingToAdopt() async {
        let mock = MockCoreClient()
        mock.previewResult = .success("toml")
        let model = makeModel(mock)
        await gotoReviewWithFile(model)
        mock.adoptReports = { _ in [Self.report("already_linked")] }
        await model.save()
        XCTAssertFalse(model.nothingToAdopt, "unknown until the dry run")
        await model.previewAdopt()
        XCTAssertTrue(model.nothingToAdopt)
        XCTAssertFalse(model.canConfirmAdopt)
    }

    /// Builds a model that duplicates the tool "zed".
    private func makeDuplicateModel(_ mock: MockCoreClient, taken: [String]) -> TemplateWizardModel {
        refreshes = 0
        return TemplateWizardModel(client: mock, homeDirectory: "/Users/tester", duplicating: "zed",
                                   takenNames: taken) { [weak self] in
            self?.refreshes += 1
        }
    }

    /// Duplicating copies every field except the name and store folder, and saves as a new tool.
    func testDuplicatePrefillsAsNewTool() async {
        let mock = MockCoreClient()
        mock.toolDraftResult = .success(existingDraft())
        mock.previewResult = .success("toml")
        let model = makeDuplicateModel(mock, taken: ["zed"])
        XCTAssertFalse(model.isEditing)
        XCTAssertTrue(model.isPrefilled)
        XCTAssertEqual(model.duplicatedFrom, "zed")
        XCTAssertEqual(model.name, "zed-copy")
        XCTAssertNil(model.draft.storeFolder)
        XCTAssertEqual(model.draft.description, "Zed Editor")
        XCTAssertEqual(model.draft.install, .brewCask(name: "zed"))
        XCTAssertEqual(model.draft.entries, existingDraft().entries)
        XCTAssertFalse(model.movesStoreFolder)
        model.next(); model.next(); model.next()
        await model.settle()
        await model.save()
        XCTAssertEqual(mock.savedDrafts.map(\.name), ["zed-copy"])
        XCTAssertTrue(mock.updates.isEmpty)
    }

    /// Edit keeps the setup script and its env; clearing the script drops it.
    func testSetupScriptPrefillsAndClears() {
        let mock = MockCoreClient()
        mock.toolDraftResult = .success(existingDraft())
        let model = makeEditModel(mock)
        XCTAssertEqual(model.setupScript, "echo \"$CONFIG_PATH\"")
        XCTAssertEqual(model.draft.setupScript, "echo \"$CONFIG_PATH\"")
        XCTAssertEqual(model.draft.setupEnv, [EnvVar(key: "K", value: "v")])
        model.setupScript = "  \n"
        XCTAssertNil(model.draft.setupScript)
    }

    /// The new install methods build drafts from their fields and prefill back.
    func testNewInstallMethodsRoundTrip() {
        let model = TemplateWizardModel(client: MockCoreClient()) {}
        model.installMethod = .multiStep
        model.multiStepScript = "echo 1\necho 2"
        model.envRows = [WizardEnvRow(key: "A", value: "1")]
        XCTAssertEqual(model.draft.install, .multiStep(script: "echo 1\necho 2", env: [EnvVar(key: "A", value: "1")]))
        model.installMethod = .download
        model.downloadURL = "https://x.dev/i.sh"
        model.downloadArgs = "-y  --quiet"
        XCTAssertEqual(model.draft.install, .download(url: "https://x.dev/i.sh", args: ["-y", "--quiet"],
                                                      env: [EnvVar(key: "A", value: "1")]))
        model.installMethod = .githubRelease
        model.githubRepo = "o/r"
        XCTAssertEqual(model.draft.install, .githubRelease(repo: "o/r", asset: nil, bin: nil))
        model.githubBin = "rg"
        XCTAssertEqual(model.draft.install, .githubRelease(repo: "o/r", asset: nil, bin: "rg"))

        let mock = MockCoreClient()
        var draft = existingDraft()
        draft.install = .githubRelease(repo: "o/r", asset: "*.zip", bin: nil)
        mock.toolDraftResult = .success(draft)
        let edit = makeEditModel(mock)
        XCTAssertEqual(edit.installMethod, .githubRelease)
        XCTAssertEqual(edit.githubAsset, "*.zip")
        XCTAssertEqual(edit.draft.install, draft.install)
    }

    /// The copy name skips names already taken.
    func testCopyNameAvoidsTakenNames() {
        XCTAssertEqual(TemplateWizardModel.copyName(of: "zed", taken: []), "zed-copy")
        XCTAssertEqual(TemplateWizardModel.copyName(of: "zed", taken: ["zed-copy", "zed-copy-2"]), "zed-copy-3")
    }

    /// A failed duplicate load shows the error and leaves the name blank.
    func testDuplicateLoadFailureSetsLoadError() {
        let mock = MockCoreClient()
        mock.toolDraftResult = .failure(DotsyncError.Message(message: "gone"))
        let model = makeDuplicateModel(mock, taken: [])
        XCTAssertEqual(model.loadError, "gone")
        XCTAssertEqual(model.name, "")
    }
}
