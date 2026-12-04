import Foundation

/// Install method choices the wizard's picker offers.
enum WizardInstallMethod: String, CaseIterable, Identifiable {
    case brewCask, brewFormula, script, multiStep, download, githubRelease, none
    var id: String { rawValue }
}

/// Installed-check choices the wizard's picker offers.
enum WizardCheckKind: String, CaseIterable, Identifiable {
    case none, app, path, command
    var id: String { rawValue }
}

/// One editable environment variable row for a script install.
struct WizardEnvRow: Identifiable, Equatable {
    let id = UUID()
    var key = ""
    var value = ""
}

/// One editable post-install command row.
struct WizardCommandRow: Identifiable, Equatable {
    let id = UUID()
    var command = ""
}

/// Wizard steps in order.
enum WizardStep: Int, CaseIterable {
    case app, install, files, review
}

/// What the wizard is doing: editing the draft, offering adopt after a save, or finished.
enum WizardStage: Equatable {
    /// Filling in the four steps.
    case editing
    /// Saved; offering to adopt the live files.
    case adoptOffer
    /// Adopt ran cleanly; showing what changed until the user closes.
    case adopted
    /// Finished; the sheet closes.
    case done
}

/// State for the "Add tool..." wizard. Core calls run off the main thread; results publish on the main actor.
@MainActor
final class TemplateWizardModel: ObservableObject {
    @Published private(set) var step: WizardStep = .app
    @Published private(set) var stage: WizardStage = .editing

    // App step
    @Published private(set) var candidates: [AppCandidate] = []
    @Published var search = ""
    @Published private(set) var discoverError: String?
    @Published var name = "" { didSet { draftChanged() } }
    @Published var descriptionText = "" { didSet { draftChanged() } }
    @Published var storeFolder = "" { didSet { draftChanged() } }
    @Published var category = "" { didSet { draftChanged() } }
    @Published private(set) var bundleId: String?

    // Install step
    @Published var installMethod: WizardInstallMethod = .none { didSet { draftChanged() } }
    @Published var packageName = "" { didSet { draftChanged() } }
    @Published var scriptCommand = "" { didSet { draftChanged() } }
    @Published var envRows: [WizardEnvRow] = [] { didSet { draftChanged() } }
    @Published var multiStepScript = "" { didSet { draftChanged() } }
    @Published var downloadURL = "" { didSet { draftChanged() } }
    /// Arguments for the downloaded file, separated by spaces.
    @Published var downloadArgs = "" { didSet { draftChanged() } }
    @Published var githubRepo = "" { didSet { draftChanged() } }
    @Published var githubAsset = "" { didSet { draftChanged() } }
    @Published var githubBin = "" { didSet { draftChanged() } }
    /// Script run once per Mac after the configs are in place; blank means none.
    @Published var setupScript = "" { didSet { draftChanged() } }
    /// Setup env from the template, kept as is (not edited in the wizard).
    private var setupEnv: [EnvVar] = []
    @Published var checkKind: WizardCheckKind = .none { didSet { draftChanged() } }
    @Published var checkValue = "" { didSet { draftChanged() } }
    @Published var postInstallRows: [WizardCommandRow] = [] { didSet { draftChanged() } }

    // Files step
    @Published private(set) var suggestions: [PathSuggestion] = []
    @Published private(set) var selectedSuggestions: Set<String> = []
    @Published private(set) var entries: [DraftEntry] = [] { didSet { draftChanged() } }

    // Review step
    @Published private(set) var previewText = ""
    @Published private(set) var previewError: String?
    @Published private(set) var saveError: String?
    @Published private(set) var savedPath: String?

    // Adopt
    @Published private(set) var adoptReports: [LinkReport] = []
    @Published private(set) var adoptDryRunDone = false
    @Published private(set) var adoptResults: [LinkReport] = []
    @Published private(set) var adoptError: String?
    @Published private(set) var adoptBusy = false

    /// Report rows the core marked as failed (it reports per-entry errors as rows, not throws).
    var adoptFailures: [LinkReport] { adoptReports.filter { $0.action == "error" } }

    /// Confirm is allowed only after a clean dry run that found something to adopt.
    var canConfirmAdopt: Bool {
        adoptDryRunDone && !adoptBusy && !nothingToAdopt && adoptFailures.isEmpty
    }

    /// True when the tool has no files, or a clean dry run found nothing that adopt would move.
    var nothingToAdopt: Bool {
        if draft.entries.isEmpty { return true }
        guard adoptDryRunDone, adoptFailures.isEmpty else { return false }
        return !adoptReports.contains { $0.action == "adopted" }
    }

    /// Name of the tool being edited, or nil when adding a new one.
    let original: String?
    /// Set when the tool being edited could not be loaded.
    @Published private(set) var loadError: String?

    /// Name of the tool this new one was duplicated from, or nil.
    let duplicatedFrom: String?

    /// Categories other tools already use, offered as quick picks.
    let knownCategories: [String]

    /// True when the wizard edits an existing tool.
    var isEditing: Bool { original != nil }
    /// True when the fields start from an existing tool (edit or duplicate), so app discovery is skipped.
    var isPrefilled: Bool { original != nil || duplicatedFrom != nil }
    /// True when an edit changes the tool's name.
    var isRenamed: Bool { original.map { $0 != draft.name } ?? false }
    /// Store folder the tool used before this edit (nil when adding).
    private var originalFolder: String?
    /// True when an edit changes where the tool's files live in the store.
    var movesStoreFolder: Bool {
        guard let originalFolder else { return false }
        return originalFolder != (draft.storeFolder ?? draft.name)
    }

    private let client: CoreClient
    private let onSaved: () async -> Void
    private let homeDirectory: String
    private var pending: Task<Void, Never>?
    private var previewGeneration = 0

    /// Creates the wizard around a core client and a callback that refreshes the app's tool list.
    /// Pass `original` to edit that tool: its current template prefills every field.
    /// Pass `duplicating` instead to start a new tool from a copy of that tool, named so it
    /// doesn't collide with `takenNames`, with its own store folder.
    init(client: CoreClient, homeDirectory: String = NSHomeDirectory(), editing original: String? = nil,
         duplicating source: String? = nil, takenNames: [String] = [], knownCategories: [String] = [],
         onSaved: @escaping () async -> Void) {
        self.client = client
        self.knownCategories = knownCategories
        self.homeDirectory = homeDirectory
        self.original = original
        self.duplicatedFrom = original == nil ? source : nil
        self.onSaved = onSaved
        if let original {
            if let existing = prefill(original) { originalFolder = existing.storeFolder ?? existing.name }
        } else if let source, prefill(source) != nil {
            name = Self.copyName(of: source, taken: Set(takenNames))
            // A blank store folder defaults to the new name, so the copy never shares the original's files.
            storeFolder = ""
        }
    }

    /// Copies an existing tool's template into the fields. Returns nil (and sets `loadError`) on failure.
    @discardableResult
    private func prefill(_ name: String) -> ToolDraft? {
        do {
            let existing = try client.toolDraft(name: name)
            self.name = existing.name
            descriptionText = existing.description ?? ""
            storeFolder = existing.storeFolder ?? ""
            category = existing.category ?? ""
            postInstallRows = existing.postInstall.map { WizardCommandRow(command: $0) }
            apply(install: existing.install)
            apply(check: existing.check)
            entries = existing.entries
            setupScript = existing.setupScript ?? ""
            setupEnv = existing.setupEnv
            return existing
        } catch {
            loadError = AppModel.describe(error)
            return nil
        }
    }

    /// First of `name-copy`, `name-copy-2`, ... that isn't in `taken`.
    static func copyName(of name: String, taken: Set<String>) -> String {
        let base = "\(name)-copy"
        guard taken.contains(base) else { return base }
        var n = 2
        while taken.contains("\(base)-\(n)") { n += 1 }
        return "\(base)-\(n)"
    }

    /// Waits for background work started by `next()`, `back()` or an edit on the review step.
    func settle() async {
        await pending?.value
    }

    // MARK: Navigation

    /// True when the current step has what it needs to move on. Zero file entries is allowed.
    var canAdvance: Bool {
        switch step {
        case .app: return !name.trimmingCharacters(in: .whitespaces).isEmpty
        case .install, .files: return true
        case .review: return false
        }
    }

    /// Moves to the next step, loading suggestions or the preview as the new step needs.
    func next() {
        guard canAdvance, let target = WizardStep(rawValue: step.rawValue + 1) else { return }
        step = target
        switch target {
        case .files:
            pending = Task { await loadSuggestions() }
        case .review:
            pending = Task { await refreshPreview() }
        default:
            break
        }
    }

    /// Moves to the previous step.
    func back() {
        guard let target = WizardStep(rawValue: step.rawValue - 1) else { return }
        step = target
    }

    // MARK: App step

    /// Candidates matching the search text by name or display name.
    var filteredCandidates: [AppCandidate] {
        let query = search.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else { return candidates }
        return candidates.filter {
            $0.name.localizedCaseInsensitiveContains(query) || $0.displayName.localizedCaseInsensitiveContains(query)
        }
    }

    /// Loads discovered apps and brew packages. A failure becomes `discoverError`.
    func loadCandidates() async {
        let client = self.client
        let result = await Task.detached { Result { try client.discoverApps() } }.value
        switch result {
        case .success(let apps):
            candidates = apps
            discoverError = nil
        case .failure(let error):
            discoverError = AppModel.describe(error)
        }
    }

    /// Prefills name, description, install and check from a discovered candidate.
    func choose(_ candidate: AppCandidate) {
        name = candidate.name
        descriptionText = candidate.displayName
        bundleId = candidate.bundleId
        apply(install: candidate.install)
        apply(check: candidate.check)
    }

    /// Clears any prefill so the user fills everything in by hand.
    func enterManually() {
        name = ""
        descriptionText = ""
        bundleId = nil
        apply(install: .none)
        apply(check: nil)
    }

    // MARK: Files step

    /// Loads existing-path suggestions for the chosen name and bundle id.
    func loadSuggestions() async {
        let client = self.client
        let name = self.name
        let bundleId = self.bundleId
        let found = await Task.detached { client.suggestPaths(name: name, bundleId: bundleId) }.value
        suggestions = found
        // Tick suggestions that are already entries (edit mode prefill).
        let lives = Set(entries.map(\.live))
        for suggestion in found where lives.contains(tildePath(suggestion.live)) {
            selectedSuggestions.insert(suggestion.live)
        }
    }

    /// Adds or removes the entry for a suggestion.
    func toggleSuggestion(_ suggestion: PathSuggestion) {
        let live = tildePath(suggestion.live)
        if selectedSuggestions.contains(suggestion.live) {
            selectedSuggestions.remove(suggestion.live)
            if let index = entries.firstIndex(where: { $0.live == live }) { entries.remove(at: index) }
        } else {
            selectedSuggestions.insert(suggestion.live)
            guard !entries.contains(where: { $0.live == live }) else { return }
            entries.append(DraftEntry(
                live: live,
                store: uniqueStore(suggestion.store.isEmpty ? client.suggestStoreName(live: live) : suggestion.store),
                strategy: suggestion.strategy,
                kind: suggestion.kind))
        }
    }

    /// Adds a picked path with the link strategy and a unique suggested store name.
    func addPath(live: String, isDirectory: Bool) {
        let live = tildePath(live)
        guard !entries.contains(where: { $0.live == live }) else { return }
        entries.append(DraftEntry(
            live: live,
            store: uniqueStore(client.suggestStoreName(live: live)),
            strategy: .link,
            kind: isDirectory ? .dir : .file))
    }

    /// Removes one entry and unticks its suggestion if it came from one.
    func removeEntry(at index: Int) {
        guard entries.indices.contains(index) else { return }
        let removed = entries.remove(at: index)
        selectedSuggestions = selectedSuggestions.filter { tildePath($0) != removed.live }
    }

    /// Sets link or copy for one entry.
    func setStrategy(_ strategy: Strategy, at index: Int) {
        guard entries.indices.contains(index) else { return }
        entries[index].strategy = strategy
    }

    /// Sets the store path for one entry.
    func setStore(_ store: String, at index: Int) {
        guard entries.indices.contains(index) else { return }
        entries[index].store = store
    }

    // MARK: Draft

    /// The draft built from every field the wizard holds.
    var draft: ToolDraft {
        let trimmedDescription = descriptionText.trimmingCharacters(in: .whitespaces)
        let trimmedFolder = storeFolder.trimmingCharacters(in: .whitespaces)
        let trimmedCategory = category.trimmingCharacters(in: .whitespaces)
        return ToolDraft(
            name: name.trimmingCharacters(in: .whitespaces),
            description: trimmedDescription.isEmpty ? nil : trimmedDescription,
            category: trimmedCategory.isEmpty ? nil : trimmedCategory,
            storeFolder: trimmedFolder.isEmpty ? nil : trimmedFolder,
            install: draftInstall,
            check: draftCheck,
            entries: entries,
            postInstall: postInstallRows
                .map { $0.command.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty },
            setupScript: setupScript.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : setupScript,
            setupEnv: setupEnv)
    }

    /// The install enum for the current method and fields.
    private var draftInstall: DraftInstall {
        switch installMethod {
        case .brewCask: return .brewCask(name: packageName)
        case .brewFormula: return .brewFormula(name: packageName)
        case .script: return .script(command: scriptCommand, env: draftEnv)
        case .multiStep: return .multiStep(script: multiStepScript, env: draftEnv)
        case .download:
            let args = downloadArgs.split(separator: " ").map(String.init)
            return .download(url: downloadURL, args: args, env: draftEnv)
        case .githubRelease:
            return .githubRelease(repo: githubRepo, asset: githubAsset.isEmpty ? nil : githubAsset,
                                  bin: githubBin.isEmpty ? nil : githubBin)
        case .none: return .none
        }
    }

    /// Env rows with a name, as core env vars.
    private var draftEnv: [EnvVar] {
        envRows.filter { !$0.key.isEmpty }.map { EnvVar(key: $0.key, value: $0.value) }
    }

    /// The check enum for the current kind and value, or nil for no check.
    private var draftCheck: DraftCheck? {
        switch checkKind {
        case .none: return nil
        case .app: return .app(app: checkValue)
        case .path: return .path(path: checkValue)
        case .command: return .command(command: checkValue)
        }
    }

    /// Copies an install spec into the editable fields.
    private func apply(install: DraftInstall) {
        packageName = ""
        scriptCommand = ""
        envRows = []
        multiStepScript = ""
        downloadURL = ""
        downloadArgs = ""
        githubRepo = ""
        githubAsset = ""
        githubBin = ""
        switch install {
        case .brewCask(let name): installMethod = .brewCask; packageName = name
        case .brewFormula(let name): installMethod = .brewFormula; packageName = name
        case .script(let command, let env):
            installMethod = .script
            scriptCommand = command
            envRows = env.map { WizardEnvRow(key: $0.key, value: $0.value) }
        case .multiStep(let script, let env):
            installMethod = .multiStep
            multiStepScript = script
            envRows = env.map { WizardEnvRow(key: $0.key, value: $0.value) }
        case .download(let url, let args, let env):
            installMethod = .download
            downloadURL = url
            downloadArgs = args.joined(separator: " ")
            envRows = env.map { WizardEnvRow(key: $0.key, value: $0.value) }
        case .githubRelease(let repo, let asset, let bin):
            installMethod = .githubRelease
            githubRepo = repo
            githubAsset = asset ?? ""
            githubBin = bin ?? ""
        case .none: installMethod = .none
        }
    }

    /// Copies a check into the editable fields.
    private func apply(check: DraftCheck?) {
        checkValue = ""
        switch check {
        case .app(let app): checkKind = .app; checkValue = app
        case .path(let path): checkKind = .path; checkValue = path
        case .command(let command): checkKind = .command; checkValue = command
        case nil: checkKind = .none
        }
    }

    /// Re-runs the preview when the draft changes while the review step is showing.
    private func draftChanged() {
        guard step == .review else { return }
        pending = Task { await refreshPreview() }
    }

    /// Makes a store name unique among current entries by appending -2, -3 and so on.
    private func uniqueStore(_ base: String) -> String {
        let taken = Set(entries.map(\.store))
        guard taken.contains(base) else { return base }
        var n = 2
        while taken.contains("\(base)-\(n)") { n += 1 }
        return "\(base)-\(n)"
    }

    /// Rewrites a path under the home directory as `~/...`.
    private func tildePath(_ path: String) -> String {
        if path == homeDirectory { return "~" }
        if path.hasPrefix(homeDirectory + "/") { return "~" + path.dropFirst(homeDirectory.count) }
        return path
    }

    // MARK: Review and save

    /// Asks the core for the TOML. Failures become `previewError`; stale results are dropped.
    func refreshPreview() async {
        previewGeneration += 1
        let generation = previewGeneration
        let client = self.client
        let draft = self.draft
        let original = self.original
        let result = await Task.detached {
            Result {
                if let original { return try client.previewTemplateEdit(original: original, draft: draft) }
                return try client.previewTemplate(draft: draft)
            }
        }.value
        guard generation == previewGeneration else { return }
        switch result {
        case .success(let text):
            previewText = text
            previewError = nil
        case .failure(let error):
            previewText = ""
            previewError = AppModel.describe(error)
        }
    }

    /// True only when the preview succeeded with non-empty text.
    var canSave: Bool { previewError == nil && !previewText.isEmpty }

    /// Saves the template, refreshes tools and offers adopt. A failure stays on review as `saveError`.
    func save() async {
        guard canSave else { return }
        let client = self.client
        let draft = self.draft
        let original = self.original
        let result = await Task.detached {
            Result {
                if let original { return try client.updateTemplate(original: original, draft: draft) }
                return try client.saveTemplate(draft: draft)
            }
        }.value
        switch result {
        case .success(let path):
            savedPath = path
            saveError = nil
            stage = .adoptOffer
            await onSaved()
        case .failure(let error):
            saveError = AppModel.describe(error)
        }
    }

    // MARK: Adopt

    /// Runs adopt as a dry run and keeps the reports for display.
    func previewAdopt() async {
        let client = self.client
        let tool = draft.name
        adoptBusy = true
        let result = await Task.detached { Result { try client.adopt(tool: tool, force: false, dryRun: true) } }.value
        adoptBusy = false
        switch result {
        case .success(let reports):
            adoptReports = reports
            adoptDryRunDone = true
            adoptError = Self.failureMessage(adoptFailures.count, verb: "can't be adopted")
        case .failure(let error):
            adoptReports = []
            adoptDryRunDone = false
            adoptError = AppModel.describe(error)
        }
    }

    /// Runs the real adopt, keeps the results, refreshes tools and finishes.
    /// Per-entry failures keep the wizard open with the reasons shown and require a new preview.
    func confirmAdopt() async {
        let client = self.client
        let tool = draft.name
        adoptBusy = true
        let result = await Task.detached { Result { try client.adopt(tool: tool, force: false, dryRun: false) } }.value
        adoptBusy = false
        switch result {
        case .success(let reports):
            adoptResults = reports
            adoptReports = reports
            if let message = Self.failureMessage(adoptFailures.count, verb: "failed to adopt") {
                adoptError = message
                adoptDryRunDone = false
            } else {
                adoptError = nil
                stage = .adopted
            }
        case .failure(let error):
            adoptError = AppModel.describe(error)
            adoptDryRunDone = false
        }
        // Some entries may have changed even when others failed, so always refresh.
        await onSaved()
    }

    /// Summary for `count` failed report rows, or nil when there are none.
    static func failureMessage(_ count: Int, verb: String) -> String? {
        guard count > 0 else { return nil }
        let noun = count == 1 ? "1 path" : "\(count) paths"
        return "\(noun) \(verb). The reason is shown on each one below."
    }

    /// Finishes without adopting.
    func skipAdopt() {
        stage = .done
    }
}
