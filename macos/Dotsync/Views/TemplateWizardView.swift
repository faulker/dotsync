import AppKit
import SwiftUI

/// Sheet that walks through creating (or editing) a tool template: app, install, files, review, then optional adopt.
struct TemplateWizardView: View {
    @ObservedObject var wizard: TemplateWizardModel
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme

    /// Colors for the current appearance.
    private var theme: Theme { Theme(scheme) }

    /// Header, the current step or adopt offer, and the footer buttons.
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            header
            Divider()
            ScrollView {
                content
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, 4)
            }
            Divider()
            footer
        }
        .padding(20)
        .frame(width: 640, height: 520)
        .background(theme.background)
        .task { if !wizard.isPrefilled { await wizard.loadCandidates() } }
        .onChange(of: wizard.stage) { stage in
            if stage == .done { dismiss() }
        }
    }

    // MARK: Header

    /// Title and the four-step indicator.
    private var header: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(headerTitle)
                .font(.system(size: 18, weight: .semibold))
                .foregroundStyle(theme.foreground)
            if wizard.stage == .editing {
                HStack(spacing: 8) {
                    ForEach(WizardStep.allCases, id: \.rawValue) { item in
                        let active = item == wizard.step
                        Text("\(item.rawValue + 1). \(title(of: item))")
                            .font(.system(size: 12, weight: active ? .semibold : .regular))
                            .foregroundStyle(active ? theme.foreground : theme.mutedForeground)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 3)
                            .background(active ? theme.accent : .clear)
                            .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMd))
                    }
                }
            }
        }
    }

    /// "Edit x", "Duplicate x" or "Add tool".
    private var headerTitle: String {
        if let original = wizard.original { return "Edit \(original)" }
        if let source = wizard.duplicatedFrom { return "Duplicate \(source)" }
        return "Add tool"
    }

    /// Label for a step in the indicator.
    private func title(of step: WizardStep) -> String {
        switch step {
        case .app: return "App"
        case .install: return "Install"
        case .files: return "Files"
        case .review: return "Review"
        }
    }

    // MARK: Content

    /// The body for the current stage and step.
    @ViewBuilder private var content: some View {
        if wizard.stage == .editing {
            switch wizard.step {
            case .app: appStep
            case .install: installStep
            case .files: filesStep
            case .review: reviewStep
            }
        } else {
            adoptStep
        }
    }

    /// Small muted explanation text.
    private func note(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 11))
            .foregroundStyle(theme.mutedForeground)
            .fixedSize(horizontal: false, vertical: true)
    }

    /// Red error text.
    private func errorText(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 12))
            .foregroundStyle(theme.destructive)
            .fixedSize(horizontal: false, vertical: true)
            .textSelection(.enabled)
    }

    /// A binding that forwards to a published model property.
    private func bind<T>(_ keyPath: ReferenceWritableKeyPath<TemplateWizardModel, T>) -> Binding<T> {
        Binding(get: { wizard[keyPath: keyPath] }, set: { wizard[keyPath: keyPath] = $0 })
    }

    // MARK: App step

    /// Search, discovered apps, and the name and description fields.
    private var appStep: some View {
        VStack(alignment: .leading, spacing: 10) {
            if wizard.isPrefilled {
                if let error = wizard.loadError { errorText(error) }
            } else {
                HStack(alignment: .bottom) {
                    ShadcnField(label: "Find an app", text: bind(\.search), theme: theme, placeholder: "Search installed apps and Homebrew packages")
                    Button("Enter manually") { wizard.enterManually() }
                        .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                }
                if let error = wizard.discoverError { errorText(error) }
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 4) {
                        ForEach(wizard.filteredCandidates, id: \.name) { candidate in
                            candidateRow(candidate)
                        }
                    }
                }
                .frame(height: 170)
                .overlay(RoundedRectangle(cornerRadius: Theme.radiusMd).stroke(theme.border, lineWidth: 1))
            }
            ShadcnField(label: "Tool name", text: bind(\.name), theme: theme,
                        help: "Lowercase with dashes. It becomes the template file name, and the store folder unless you set one below.")
            ShadcnField(label: "Description (optional)", text: bind(\.descriptionText), theme: theme)
            categoryField
            ShadcnField(label: "Store folder (optional)", text: bind(\.storeFolder), theme: theme,
                        help: "Folder name in the synced store. Use different folders for different setups, like zed-work and zed-personal, and turn on only the right one on each Mac. Defaults to the tool name.",
                        placeholder: wizard.name.isEmpty ? "tool name" : wizard.name)
            if wizard.movesStoreFolder {
                note("This moves the tool's store folder and relinks its files on this Mac. On your other Macs, use \"Use synced\" from the menu bar after the change syncs.")
            }
        }
    }

    /// Category text field with a menu of categories other tools already use.
    private var categoryField: some View {
        VStack(alignment: .leading, spacing: 4) {
            ShadcnField(label: "Category (optional)", text: bind(\.category), theme: theme,
                        help: "Groups tools in the menu bar and Settings, like Editors or Shell.",
                        placeholder: "Uncategorized")
            if !wizard.knownCategories.isEmpty {
                Menu("Use an existing category") {
                    ForEach(wizard.knownCategories, id: \.self) { name in
                        Button(name) { wizard.category = name }
                    }
                }
                .menuStyle(.button)
                .buttonStyle(.borderless)
                .fixedSize()
                .font(.system(size: 12))
            }
        }
    }

    /// One selectable discovered app row.
    private func candidateRow(_ candidate: AppCandidate) -> some View {
        let selected = wizard.name == candidate.name
        return Button { wizard.choose(candidate) } label: {
            HStack(spacing: 8) {
                Text(candidate.displayName)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(theme.foreground)
                Text(sourceLabel(candidate.source))
                    .font(.system(size: 10, weight: .medium))
                    .foregroundStyle(theme.secondaryForeground)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 1)
                    .background(theme.secondary)
                    .clipShape(Capsule())
                Spacer()
                if let bundle = candidate.bundleId {
                    Text(bundle)
                        .font(.system(size: 11))
                        .foregroundStyle(theme.mutedForeground)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .background(selected ? theme.accent : .clear)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    /// Badge text for where a candidate came from.
    private func sourceLabel(_ source: AppSource) -> String {
        switch source {
        case .app: return "App"
        case .brewCask: return "Cask"
        case .brewFormula: return "Formula"
        }
    }

    // MARK: Install step

    /// Install method, its fields, and the installed check.
    private var installStep: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Install").font(.system(size: 13, weight: .semibold)).foregroundStyle(theme.foreground)
            Picker("Method", selection: bind(\.installMethod)) {
                Text("Homebrew cask").tag(WizardInstallMethod.brewCask)
                Text("Homebrew formula").tag(WizardInstallMethod.brewFormula)
                Text("Script").tag(WizardInstallMethod.script)
                Text("Multi-step script").tag(WizardInstallMethod.multiStep)
                Text("Download and run").tag(WizardInstallMethod.download)
                Text("GitHub release").tag(WizardInstallMethod.githubRelease)
                Text("None").tag(WizardInstallMethod.none)
            }
            .pickerStyle(.menu)
            .labelsHidden()
            .fixedSize()
            switch wizard.installMethod {
            case .brewCask, .brewFormula:
                ShadcnField(label: "Package name", text: bind(\.packageName), theme: theme)
            case .script:
                ShadcnField(label: "Command", text: bind(\.scriptCommand), theme: theme,
                            help: "Runs in a shell when you choose Install on this tool.")
                envEditor
            case .multiStep:
                ShadcnTextArea(label: "Script", text: bind(\.multiStepScript), theme: theme,
                               help: "Runs line by line in a shell and stops at the first failing line. \(Self.variablesHelp)")
                envEditor
            case .download:
                ShadcnField(label: "URL", text: bind(\.downloadURL), theme: theme,
                            help: "https only. A .pkg opens Installer, a .sh runs in a shell, anything else runs as a program.",
                            placeholder: "https://example.com/install.sh")
                ShadcnField(label: "Arguments", text: bind(\.downloadArgs), theme: theme,
                            help: "Passed to the downloaded file, separated by spaces.")
                envEditor
            case .githubRelease:
                ShadcnField(label: "Repository", text: bind(\.githubRepo), theme: theme,
                            help: "Installs the latest release for this Mac. Apps go to ~/Applications, programs to ~/.local/bin.",
                            placeholder: "owner/name")
                ShadcnField(label: "Asset pattern (optional)", text: bind(\.githubAsset), theme: theme,
                            help: "Picks the download when the automatic choice is wrong. * and ? work as wildcards.",
                            placeholder: "*-aarch64-apple-darwin.tar.gz")
                ShadcnField(label: "Program name (optional)", text: bind(\.githubBin), theme: theme,
                            help: "Which program to install when the release holds several.")
            case .none:
                note("dotsync will not install this tool. It only syncs its files.")
            }
            Divider()
            Text("Installed check").font(.system(size: 13, weight: .semibold)).foregroundStyle(theme.foreground)
            Picker("Check", selection: bind(\.checkKind)) {
                Text("None").tag(WizardCheckKind.none)
                Text("App bundle").tag(WizardCheckKind.app)
                Text("Path exists").tag(WizardCheckKind.path)
                Text("Command succeeds").tag(WizardCheckKind.command)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            if wizard.checkKind != .none {
                ShadcnField(label: "Value", text: bind(\.checkValue), theme: theme, placeholder: checkPlaceholder)
            }
            Divider()
            postInstallEditor
            Divider()
            ShadcnTextArea(label: "Setup script (optional)", text: bind(\.setupScript), theme: theme,
                           help: "Runs once on each Mac after the tool's files are in place. \(Self.variablesHelp)",
                           height: 80)
        }
    }

    /// Explains the variables scripts can use.
    private static let variablesHelp =
        "Use ${CONFIG_PATH} for the first file's path on this Mac, or ${CONFIG_PATH_1}, ${CONFIG_PATH_2}... for each file in order."

    /// Editable list of commands run after a successful install.
    private var postInstallEditor: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("After install").font(.system(size: 13, weight: .semibold)).foregroundStyle(theme.foreground)
            note("Commands run in a shell, in order, right after dotsync installs this tool. They are skipped when the tool is already installed, and a failing command stops the rest.")
            ForEach(Array(wizard.postInstallRows.enumerated()), id: \.element.id) { index, _ in
                HStack(spacing: 6) {
                    ShadcnField(label: "", text: commandBinding(index), theme: theme,
                                placeholder: "defaults write com.example.app Key -bool true")
                    Button("Remove") { wizard.postInstallRows.remove(at: index) }
                        .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
                }
            }
            Button("Add command") { wizard.postInstallRows.append(WizardCommandRow()) }
                .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
        }
    }

    /// Binding to one post-install command, tolerant of the row vanishing mid-update.
    private func commandBinding(_ index: Int) -> Binding<String> {
        Binding(
            get: { wizard.postInstallRows.indices.contains(index) ? wizard.postInstallRows[index].command : "" },
            set: { value in
                guard wizard.postInstallRows.indices.contains(index) else { return }
                wizard.postInstallRows[index].command = value
            })
    }

    /// Example value for the selected installed check, shown as a field placeholder.
    private var checkPlaceholder: String {
        switch wizard.checkKind {
        case .none: return ""
        case .app: return "/Applications/Example.app"
        case .path: return "~/.example"
        case .command: return "command -v example"
        }
    }

    /// Editable environment variable rows for a script install.
    private var envEditor: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Environment variables").font(.system(size: 12, weight: .medium)).foregroundStyle(theme.foreground)
            ForEach(Array(wizard.envRows.enumerated()), id: \.element.id) { index, _ in
                HStack(spacing: 6) {
                    ShadcnField(label: "", text: envBinding(index, \.key), theme: theme, placeholder: "KEY")
                    ShadcnField(label: "", text: envBinding(index, \.value), theme: theme, placeholder: "value")
                    Button("Remove") { wizard.envRows.remove(at: index) }
                        .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
                }
            }
            Button("Add variable") { wizard.envRows.append(WizardEnvRow()) }
                .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
        }
    }

    /// Binding to one field of one env row, tolerant of the row vanishing mid-update.
    private func envBinding(_ index: Int, _ keyPath: WritableKeyPath<WizardEnvRow, String>) -> Binding<String> {
        Binding(
            get: { wizard.envRows.indices.contains(index) ? wizard.envRows[index][keyPath: keyPath] : "" },
            set: { value in
                guard wizard.envRows.indices.contains(index) else { return }
                wizard.envRows[index][keyPath: keyPath] = value
            })
    }

    // MARK: Files step

    /// Suggested paths, the picker button, and the chosen entries.
    private var filesStep: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Suggested files").font(.system(size: 13, weight: .semibold)).foregroundStyle(theme.foreground)
            if wizard.suggestions.isEmpty {
                note("No existing config files were found for this app. Add them yourself below.")
            }
            ForEach(wizard.suggestions, id: \.live) { suggestion in
                Toggle(isOn: Binding(
                    get: { wizard.selectedSuggestions.contains(suggestion.live) },
                    set: { _ in wizard.toggleSuggestion(suggestion) }
                )) {
                    HStack(spacing: 6) {
                        Text(suggestion.live).font(.system(size: 12)).foregroundStyle(theme.foreground)
                        note("\(suggestion.kind == .dir ? "folder" : "file"), \(suggestion.strategy == .link ? "link" : "copy")")
                    }
                }
                .toggleStyle(.checkbox)
            }
            Button("Add file or folder...") { pickPath() }
                .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
            Divider()
            Text("Files to sync").font(.system(size: 13, weight: .semibold)).foregroundStyle(theme.foreground)
            if wizard.entries.isEmpty {
                note("No files yet. You can save a tool with none and add them later.")
            }
            ForEach(Array(wizard.entries.enumerated()), id: \.offset) { index, entry in
                ShadcnCard(theme: theme) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(entry.live).font(.system(size: 12, weight: .medium)).foregroundStyle(theme.foreground)
                        HStack(alignment: .bottom, spacing: 8) {
                            ShadcnField(label: "Store name", text: Binding(
                                get: { wizard.entries.indices.contains(index) ? wizard.entries[index].store : "" },
                                set: { wizard.setStore($0, at: index) }
                            ), theme: theme)
                            Picker("", selection: Binding(
                                get: { wizard.entries.indices.contains(index) ? wizard.entries[index].strategy : .link },
                                set: { wizard.setStrategy($0, at: index) }
                            )) {
                                Text("Link").tag(Strategy.link)
                                Text("Copy").tag(Strategy.copy)
                            }
                            .pickerStyle(.segmented)
                            .labelsHidden()
                            .frame(width: 120)
                            Button("Remove") { wizard.removeEntry(at: index) }
                                .buttonStyle(ShadcnButtonStyle(kind: .destructive, theme: theme))
                        }
                    }
                }
            }
        }
    }

    /// Asks for a file or folder, starting in the home directory with hidden files shown.
    private func pickPath() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.showsHiddenFiles = true
        panel.directoryURL = URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)
        panel.prompt = "Add"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let isDirectory = (try? url.resourceValues(forKeys: [.isDirectoryKey]))?.isDirectory ?? false
        wizard.addPath(live: url.path, isDirectory: isDirectory)
    }

    // MARK: Review step

    /// The generated TOML, or the validation error.
    private var reviewStep: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Review template").font(.system(size: 13, weight: .semibold)).foregroundStyle(theme.foreground)
            if let error = wizard.previewError { errorText(error) }
            ScrollView {
                Text(wizard.previewText)
                    .font(.system(size: 12, design: .monospaced))
                    .foregroundStyle(theme.foreground)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(8)
            }
            .frame(minHeight: 250)
            .background(theme.card)
            .overlay(RoundedRectangle(cornerRadius: Theme.radiusMd).stroke(theme.border, lineWidth: 1))
            if wizard.movesStoreFolder {
                note("This moves the tool's store folder and relinks its files on this Mac. On your other Macs, use \"Use synced\" from the menu bar after the change syncs.")
            }
            if let error = wizard.saveError { errorText(error) }
        }
    }

    // MARK: Adopt

    /// After saving: explains adopt, previews it, and confirms or skips.
    /// Once adopt has run cleanly it shows what changed instead.
    private var adoptStep: some View {
        let adopted = wizard.stage == .adopted
        return VStack(alignment: .leading, spacing: 10) {
            Text(adopted ? "Adopted" : "Saved to \(wizard.savedPath ?? "the templates folder")")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(theme.foreground)
                .textSelection(.enabled)
            if adopted {
                note("Your config files now live in dotsync's store and sync from there.")
            } else if wizard.draft.entries.isEmpty {
                note("This tool has no config files, so there is nothing to adopt.")
            } else {
                note("Adopt now moves your current config files into dotsync's store and replaces them with links (or keeps copies in sync). Preview first to see what would change. Nothing changes until you confirm. You can also skip and adopt later from the menu bar.")
            }
            if let error = wizard.adoptError { errorText(error) }
            if wizard.adoptBusy { note("Working...") }
            if wizard.adoptDryRunDone && wizard.nothingToAdopt {
                note("Nothing to adopt. Everything is already in place.")
            }
            if !adopted && wizard.adoptDryRunDone && wizard.canConfirmAdopt {
                Text("Preview only. Confirm adopt makes these changes:")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(theme.foreground)
            }
            ForEach(Array(wizard.adoptReports.enumerated()), id: \.offset) { _, report in
                adoptRow(report, preview: !adopted && wizard.adoptDryRunDone)
            }
        }
    }

    /// One adopt report row. Failures are red and show the core's reason.
    private func adoptRow(_ report: LinkReport, preview: Bool) -> some View {
        let failed = report.action == "error"
        return ShadcnCard(theme: theme) {
            VStack(alignment: .leading, spacing: 2) {
                Label("\(Self.adoptLabel(report.action, preview: preview)): \(report.live)",
                      systemImage: failed ? "xmark.octagon.fill" : "checkmark.circle")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(failed ? theme.destructive : theme.foreground)
                    .textSelection(.enabled)
                if !report.detail.isEmpty {
                    Text(report.detail)
                        .font(.system(size: 11))
                        .foregroundStyle(failed ? theme.destructive : theme.mutedForeground)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    /// Plain-language label for a core link action.
    static func adoptLabel(_ action: String, preview: Bool) -> String {
        switch action {
        case "adopted": return preview ? "Will adopt" : "Adopted"
        case "already_linked": return "Already linked"
        case "in_sync": return "Already in sync"
        case "error": return "Can't adopt"
        default: return action.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    // MARK: Footer

    /// Cancel, Back and Next/Save, or the adopt actions.
    @ViewBuilder private var footer: some View {
        HStack {
            if wizard.stage == .editing {
                Button("Cancel") { dismiss() }
                    .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
                Spacer()
                Button("Back") { wizard.back() }
                    .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                    .disabled(wizard.step == .app)
                if wizard.step == .review {
                    Button(wizard.isEditing ? "Save changes" : "Save") { Task { await wizard.save() } }
                        .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
                        .disabled(!wizard.canSave)
                } else {
                    Button("Next") { wizard.next() }
                        .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
                        .disabled(!wizard.canAdvance)
                }
            } else if wizard.stage == .adopted {
                Spacer()
                Button("Done") { wizard.skipAdopt() }
                    .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
            } else if wizard.nothingToAdopt {
                Spacer()
                Button("Finish") { wizard.skipAdopt() }
                    .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
            } else {
                Button("Skip") { wizard.skipAdopt() }
                    .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
                    .disabled(wizard.adoptBusy)
                Spacer()
                Button("Preview adopt") { Task { await wizard.previewAdopt() } }
                    .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                    .disabled(wizard.adoptBusy)
                Button("Confirm adopt") { Task { await wizard.confirmAdopt() } }
                    .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
                    .disabled(!wizard.canConfirmAdopt)
            }
        }
    }
}
