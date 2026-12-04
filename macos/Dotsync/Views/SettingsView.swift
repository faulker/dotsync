import AppKit
import SwiftUI

/// Settings sections, shown as a shadcn sidebar.
enum SettingsSection: String, CaseIterable, Identifiable {
    case targets
    case sync
    case tools
    case general
    case updates

    /// Sidebar label.
    var id: String { rawValue }

    /// Title shown in the sidebar.
    var title: String {
        switch self {
        case .targets: return "Sync Targets"
        case .sync: return "Schedule"
        case .tools: return "Tools"
        case .general: return "General"
        case .updates: return "Updates"
        }
    }
}

/// Settings window: sidebar plus one section card.
struct SettingsView: View {
    @ObservedObject var model: AppModel
    var updater: Updater
    @Environment(\.colorScheme) private var scheme
    @State private var section: SettingsSection = .targets

    /// Colors for the current appearance.
    private var theme: Theme { Theme(scheme) }

    /// Sidebar and the selected section.
    var body: some View {
        HStack(spacing: 0) {
            sidebar
            sectionContent
                .padding(20)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .background(theme.background)
        }
        .frame(minWidth: 720, minHeight: 480)
        .task { await model.loadSettings() }
        .onAppear { if model.reviewRequest != nil || model.setupChoice != nil { section = .tools } }
        .onChange(of: model.reviewRequest) { request in
            if request != nil { section = .tools }
        }
        .onChange(of: model.setupChoice?.tool) { tool in
            if tool != nil { section = .tools }
        }
    }

    /// Narrow section list.
    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(SettingsSection.allCases) { item in
                // Frame and contentShape live inside the label so the whole row is clickable.
                Button { section = item } label: {
                    Text(item.title)
                        .font(.system(size: 13, weight: section == item ? .medium : .regular))
                        .foregroundStyle(section == item ? theme.sidebarAccentForeground : theme.sidebarForeground)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(section == item ? theme.sidebarAccent : .clear)
                        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMd))
                        .contentShape(RoundedRectangle(cornerRadius: Theme.radiusMd))
                }
                .buttonStyle(.plain)
            }
            Spacer()
        }
        .padding(8)
        .frame(width: 168)
        .background(theme.sidebar)
    }

    /// The selected section.
    @ViewBuilder private var sectionContent: some View {
        switch section {
        case .targets: TargetsSection(model: model, theme: theme)
        case .sync: SyncSection(model: model, theme: theme)
        case .tools: ToolsSection(model: model, theme: theme)
        case .general: GeneralSection(model: model, theme: theme)
        case .updates: UpdatesSection(updater: updater, theme: theme)
        }
    }
}

/// Section title with a one-paragraph explanation under it.
private struct SectionHeader: View {
    var title: String
    var detail: String
    var theme: Theme

    /// Title and muted description.
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(.system(size: 18, weight: .semibold))
                .foregroundStyle(theme.foreground)
            Text(detail)
                .font(.system(size: 12))
                .foregroundStyle(theme.mutedForeground)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// Card heading with a short description.
private struct CardHeader: View {
    var title: String
    var detail: String
    var theme: Theme

    /// Title and muted description.
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(theme.foreground)
            Text(detail)
                .font(.system(size: 12))
                .foregroundStyle(theme.mutedForeground)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// One S3 target and one folder target. Each is a card that shows a short
/// summary once saved and expands into its form for adding or editing.
/// Secrets are saved through the core, never shown back.
private struct TargetsSection: View {
    @ObservedObject var model: AppModel
    var theme: Theme

    /// Both target slots.
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                SectionHeader(
                    title: "Sync Targets",
                    detail: "Where dotsync keeps the shared copy of your configs. Every Mac that points at the same target stays in sync. You can set up one cloud storage target, one synced folder, or both.",
                    theme: theme
                )
                // Saved targets first, so empty slots never push them out of view.
                if model.s3Target == nil {
                    FolderTargetCard(model: model, theme: theme, saved: model.folderTarget)
                    S3TargetCard(model: model, theme: theme, saved: model.s3Target)
                } else {
                    S3TargetCard(model: model, theme: theme, saved: model.s3Target)
                    FolderTargetCard(model: model, theme: theme, saved: model.folderTarget)
                }
                if let error = model.lastError {
                    Text(error)
                        .font(.system(size: 12))
                        .foregroundStyle(theme.destructive)
                        .textSelection(.enabled)
                }
            }
        }
    }
}

/// Collapsed summary of a saved target: title, detail line, and its actions.
private struct TargetSummary: View {
    @ObservedObject var model: AppModel
    var theme: Theme
    var target: TargetInfo
    var title: String
    var detail: String
    var onEdit: () -> Void

    /// Summary row plus the last connection test result.
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top) {
                Image(systemName: target.kind == "s3" ? "cloud" : "folder")
                    .foregroundStyle(theme.mutedForeground)
                    .padding(.top, 2)
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(title) · \(target.id)")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(theme.foreground)
                    Text(detail)
                        .font(.system(size: 12))
                        .foregroundStyle(theme.mutedForeground)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                Spacer()
                Button("Test") { Task { await model.testConnection(id: target.id) } }
                    .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                Button("Edit", action: onEdit)
                    .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                Button("Remove") { Task { await model.removeTarget(target.id) } }
                    .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
            }
            if model.connectionTargetId == target.id, let message = model.connectionMessage {
                connectionResult(message, ok: model.connectionOk)
            }
        }
    }

    /// Result of the last connection test. `ok` is nil while the test is still running.
    private func connectionResult(_ message: String, ok: Bool?) -> some View {
        let icon = ok == nil ? "clock" : (ok == true ? "checkmark.circle.fill" : "xmark.octagon.fill")
        let color = ok == false ? theme.destructive : theme.foreground
        return Label(message, systemImage: icon)
            .font(.system(size: 12))
            .foregroundStyle(color)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// Compact row for a slot that has no target yet; Set up opens the form.
private struct EmptySlot: View {
    var theme: Theme
    var icon: String
    var title: String
    var detail: String
    var onSetUp: () -> Void

    /// The row.
    var body: some View {
        HStack(alignment: .top) {
            Image(systemName: icon)
                .foregroundStyle(theme.mutedForeground)
                .padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(theme.foreground)
                Text(detail)
                    .font(.system(size: 12))
                    .foregroundStyle(theme.mutedForeground)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer()
            Button("Set up...", action: onSetUp)
                .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
        }
    }
}

/// Form footer: Save plus Cancel when editing an existing target.
private struct FormButtons: View {
    var theme: Theme
    var saveTitle: String
    var showsCancel: Bool
    var onSave: () -> Void
    var onCancel: () -> Void

    /// The buttons.
    var body: some View {
        HStack(spacing: 8) {
            Button(saveTitle, action: onSave)
                .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
            if showsCancel {
                Button("Cancel", action: onCancel)
                    .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
            }
        }
    }
}

/// The S3-compatible target slot. Access key and secret go to the core's Keychain API.
private struct S3TargetCard: View {
    @ObservedObject var model: AppModel
    var theme: Theme
    var saved: TargetInfo?

    @State private var editing = false
    @State private var id = ""
    @State private var endpoint = ""
    @State private var region = "auto"
    @State private var bucket = ""
    @State private var prefix = ""
    @State private var pathStyle = true
    @State private var accessKey = ""
    @State private var secretKey = ""

    /// Summary when saved and not editing; the form otherwise.
    var body: some View {
        ShadcnCard(theme: theme) {
            if let saved, !editing {
                TargetSummary(model: model, theme: theme, target: saved, title: "Cloud storage",
                              detail: describe(saved), onEdit: { startEditing(saved) })
            } else if saved == nil && !editing {
                EmptySlot(theme: theme, icon: "cloud", title: "Cloud storage (S3)",
                          detail: "Not set up. Amazon S3, Cloudflare R2, Backblaze B2, MinIO, and other S3-compatible services.",
                          onSetUp: { editing = true })
            } else {
                form
            }
        }
    }

    /// Bucket and folder for the summary line.
    private func describe(_ target: TargetInfo) -> String {
        let folder = target.prefix.isEmpty ? "" : "/\(target.prefix)"
        return "\(target.bucket)\(folder) · \(target.endpoint)"
    }

    /// Copies the saved target into the fields and opens the form.
    private func startEditing(_ target: TargetInfo) {
        id = target.id
        endpoint = target.endpoint
        region = target.region
        bucket = target.bucket
        prefix = target.prefix
        pathStyle = target.pathStyle
        accessKey = ""
        secretKey = ""
        editing = true
    }

    /// The add or edit form.
    private var form: some View {
        VStack(alignment: .leading, spacing: 8) {
            CardHeader(
                title: saved == nil ? "Add cloud storage (S3-compatible)" : "Edit cloud storage",
                detail: "Amazon S3, Cloudflare R2, Backblaze B2, MinIO, or any service that speaks the S3 API.",
                theme: theme
            )
            if saved == nil {
                ShadcnField(label: "Name", text: $id, theme: theme,
                            help: "A short label for this target. Shown in the menu and logs.", placeholder: "r2")
            }
            ShadcnField(label: "Endpoint URL", text: $endpoint, theme: theme,
                        help: "The storage service's API address.",
                        placeholder: "https://ACCOUNT_ID.r2.cloudflarestorage.com")
            ShadcnField(label: "Region", text: $region, theme: theme,
                        help: "Use auto for Cloudflare R2. Otherwise your provider's region, like us-east-1.",
                        placeholder: "auto")
            ShadcnField(label: "Bucket", text: $bucket, theme: theme,
                        help: "The bucket must already exist.", placeholder: "dotsync")
            ShadcnField(label: "Folder in bucket (optional)", text: $prefix, theme: theme,
                        help: "Keeps dotsync's files under this path. Leave blank to use the bucket root.",
                        placeholder: "configs")
            VStack(alignment: .leading, spacing: 2) {
                Toggle("Path-style addressing", isOn: $pathStyle)
                    .font(.system(size: 13))
                    .foregroundStyle(theme.foreground)
                Text("On for Cloudflare R2 and MinIO. Off for Backblaze B2 and most AWS buckets.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedForeground)
            }
            let keyHint = saved == nil ? "" : "Saved in Keychain. Leave blank to keep"
            ShadcnField(label: "Access key ID", text: $accessKey, theme: theme, placeholder: keyHint)
            ShadcnField(label: "Secret access key", text: $secretKey, theme: theme, secure: true,
                        help: "Both keys are saved in your macOS Keychain, never in config.toml.",
                        placeholder: keyHint)
            FormButtons(theme: theme, saveTitle: saved == nil ? "Add cloud target" : "Save changes",
                        showsCancel: true, onSave: save, onCancel: { editing = false })
        }
    }

    /// Saves, then collapses the card on success.
    private func save() {
        Task {
            let ok = await model.saveS3(
                id: id.trimmingCharacters(in: .whitespaces),
                endpoint: endpoint.trimmingCharacters(in: .whitespaces),
                region: region.trimmingCharacters(in: .whitespaces),
                bucket: bucket.trimmingCharacters(in: .whitespaces),
                prefix: prefix,
                pathStyle: pathStyle,
                accessKey: accessKey,
                secretKey: secretKey
            )
            if ok {
                editing = false
                accessKey = ""
                secretKey = ""
            }
        }
    }
}

/// The synced-folder target slot.
private struct FolderTargetCard: View {
    @ObservedObject var model: AppModel
    var theme: Theme
    var saved: TargetInfo?

    @State private var editing = false
    @State private var id = ""
    @State private var path = ""

    /// Summary when saved and not editing; the form otherwise.
    var body: some View {
        ShadcnCard(theme: theme) {
            if let saved, !editing {
                TargetSummary(model: model, theme: theme, target: saved, title: "Synced folder",
                              detail: saved.path, onEdit: {
                                  id = saved.id
                                  path = saved.path
                                  editing = true
                              })
            } else if saved == nil && !editing {
                EmptySlot(theme: theme, icon: "folder", title: "Synced folder",
                          detail: "Not set up. A folder iCloud Drive, Google Drive, Dropbox, or a network share already syncs.",
                          onSetUp: { editing = true })
            } else {
                form
            }
        }
    }

    /// The add or edit form.
    private var form: some View {
        VStack(alignment: .leading, spacing: 8) {
            CardHeader(
                title: saved == nil ? "Add a synced folder" : "Edit synced folder",
                detail: "A folder that something else already syncs between your Macs, like iCloud Drive, Google Drive, Dropbox, or a network share. dotsync writes its copy there and that service carries it to your other Macs.",
                theme: theme
            )
            if saved == nil {
                ShadcnField(label: "Name", text: $id, theme: theme,
                            help: "A short label for this target. Shown in the menu and logs.", placeholder: "drive")
            }
            HStack(alignment: .top) {
                ShadcnField(label: "Folder location", text: $path, theme: theme,
                            help: "dotsync creates its files inside this folder. ~ is expanded to your home folder.",
                            placeholder: "~/My Drive/Backup/dotsync")
                Button("Browse...") { path = pickFolder() ?? path }
                    .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                    .padding(.top, 20)
            }
            FormButtons(theme: theme, saveTitle: saved == nil ? "Add folder target" : "Save changes",
                        showsCancel: true, onSave: save, onCancel: { editing = false })
        }
    }

    /// Saves, then collapses the card on success.
    private func save() {
        Task {
            let ok = await model.saveFolder(
                id: id.trimmingCharacters(in: .whitespaces),
                path: path.trimmingCharacters(in: .whitespaces)
            )
            if ok { editing = false }
        }
    }

    /// Asks for a directory and returns its path.
    private func pickFolder() -> String? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.prompt = "Choose"
        guard panel.runModal() == .OK else { return nil }
        return panel.url?.path
    }
}

/// Poll interval and debounce.
private struct SyncSection: View {
    @ObservedObject var model: AppModel
    var theme: Theme
    @State private var poll = "5"
    @State private var debounce = "10"
    @State private var inputError: String?

    /// Interval fields. Defaults match the core: 5 minutes and 10 seconds.
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionHeader(
                title: "Schedule",
                detail: "How often dotsync looks for changes, both from your other Macs and on this one.",
                theme: theme
            )
            ShadcnField(label: "Check other Macs every (minutes)", text: $poll, theme: theme,
                        help: "How often to download changes made on your other Macs. Default 5.", width: 96)
            ShadcnField(label: "Wait after a local edit (seconds)", text: $debounce, theme: theme,
                        help: "After you save a config, dotsync waits this long before uploading, so a burst of saves becomes one sync. Default 10.", width: 96)
            Button("Save") { save() }
                .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
            if let error = inputError ?? model.lastError {
                Text(error).font(.system(size: 12)).foregroundStyle(theme.destructive)
            }
        }
        .onAppear { apply() }
        .onChange(of: model.settings) { _ in apply() }
    }

    /// Copies saved intervals into the fields.
    private func apply() {
        guard let settings = model.settings else { return }
        poll = PollInterval.minutesText(seconds: settings.pollIntervalSecs)
        debounce = String(settings.debounceSecs)
    }

    /// Writes the intervals, keeping the current machine name.
    private func save() {
        let machine = model.settings?.machineName ?? ""
        guard let pollValue = PollInterval.seconds(minutesText: poll) else {
            inputError = "Enter the check interval as whole minutes, 1 or more."
            return
        }
        inputError = nil
        let debounceValue = UInt64(debounce.trimmingCharacters(in: .whitespaces)) ?? 0
        Task { await model.saveSettings(machineName: machine, pollIntervalSecs: pollValue, debounceSecs: debounceValue) }
    }
}

/// Enable tools, open the templates folder, import a backup.
private struct ToolsSection: View {
    @ObservedObject var model: AppModel
    var theme: Theme
    @State private var wizard: TemplateWizardModel?
    @State private var pendingDelete: String?
    @State private var reviewing: TemplateReview?
    @State private var query = ""
    @State private var filter: ToolFilter = .all
    /// Tool the "New profile" sheet is open for.
    @State private var newProfileTool: ToolInfo?

    /// Tools left after the search text and enabled filter.
    private var visibleTools: [ToolInfo] { filter.apply(model.tools, query: query) }

    /// Visible tools grouped by category (one unnamed group when no tool has one).
    private var visibleGroups: [ToolGroup] {
        showsGroupHeaders ? ToolGroup.make(visibleTools) : [ToolGroup(category: "", tools: visibleTools)]
    }

    /// Category headers appear once any template sets a category.
    private var showsGroupHeaders: Bool { ToolGroup.hasCategories(model.tools) }

    /// Categories in use, offered in the wizard.
    private var knownCategories: [String] { ToolGroup.categories(model.tools) }

    /// One tool's card: toggle, details and actions.
    private func toolCard(_ tool: ToolInfo) -> some View {
        ShadcnCard(theme: theme) {
            HStack(spacing: 8) {
                Toggle(isOn: Binding(
                    get: { tool.enabled },
                    set: { value in Task { await model.setToolEnabled(tool.name, enabled: value) } }
                )) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(tool.name)
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(theme.foreground)
                        if !tool.description.isEmpty {
                            Text(tool.description)
                                .font(.system(size: 12))
                                .foregroundStyle(theme.mutedForeground)
                        }
                        if tool.storeFolder != tool.name {
                            Text("Store folder: \(tool.storeFolder)")
                                .font(.system(size: 11))
                                .foregroundStyle(theme.mutedForeground)
                        }
                        if let activity = AppModel.activityText(tool) {
                            Text(activity)
                                .font(.system(size: 11))
                                .foregroundStyle(theme.mutedForeground)
                        }
                    }
                }
                .toggleStyle(.switch)
                if tool.approved, !tool.entries.isEmpty { profileMenu(tool) }
                if !tool.enabled {
                    Button("Set up") { Task { await model.setupTool(tool.name) } }
                        .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
                        .disabled(model.busyTool != nil)
                        .help(ToolAction.setup.help)
                } else if !tool.approved {
                    StatusBadge(text: "needs review", theme: theme)
                    Button("Review...") { openReview(tool.name) }
                        .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
                }
                if tool.enabled, tool.approved, tool.hasSetup {
                    Button("Run setup") { Task { await model.runSetupScript(tool.name) } }
                        .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                        .disabled(model.busyTool != nil)
                        .help("Run this tool's setup script again on this Mac")
                }
                Button("Edit") {
                    wizard = TemplateWizardModel(client: model.client, editing: tool.name,
                                                 knownCategories: knownCategories,
                                                 onSaved: { await model.refresh() })
                }
                .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                Button("Duplicate") {
                    wizard = TemplateWizardModel(client: model.client, duplicating: tool.name,
                                                 takenNames: model.tools.map(\.name),
                                                 knownCategories: knownCategories,
                                                 onSaved: { await model.refresh() })
                }
                .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                Button("Delete") { pendingDelete = tool.name }
                    .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
            }
        }
    }

    /// Profile picker: switch to an existing config profile, or make a new one.
    private func profileMenu(_ tool: ToolInfo) -> some View {
        let profiles = tool.profiles.isEmpty ? ["default"] : tool.profiles
        return Menu {
            ForEach(profiles, id: \.self) { profile in
                Button {
                    Task { await model.setToolProfile(tool.name, profile: profile, source: .synced) }
                } label: {
                    if profile == tool.profile {
                        Label(profile, systemImage: "checkmark")
                    } else {
                        Text(profile)
                    }
                }
                .disabled(profile == tool.profile)
            }
            Divider()
            Button("New profile...") { newProfileTool = tool }
        } label: {
            Text("Profile: \(tool.profile.isEmpty ? "default" : tool.profile)")
        }
        .menuStyle(.button)
        .fixedSize()
        .disabled(model.busyTool != nil)
        .help("Config profile this Mac uses for \(tool.name). Each profile keeps its own synced copy of the config files, so one tool can use a work config here and a personal one on another Mac.")
    }

    /// Tool list and the two folder actions.
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                SectionHeader(
                    title: "Tools",
                    detail: "The apps whose configs dotsync manages. Tools synced from another Mac start off: use Set up to install one and put its synced config in place. Two tools that share a config path (say zed-work and zed-personal) can't both be on for the same Mac.",
                    theme: theme
                )
                HStack {
                    Button("Add tool...") {
                        wizard = TemplateWizardModel(client: model.client, knownCategories: knownCategories,
                                                     onSaved: { await model.refresh() })
                    }
                    .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
                    Button("Open templates folder") { openTemplates() }
                        .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                    Button("Import from old backup...") { importBackup() }
                        .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                    Button("Check for tool updates") { Task { await model.checkForUpdates(force: true) } }
                        .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                        .help("Look for newer GitHub releases of tools installed from one")
                }
                Text("Each tool is a TOML template. Drop a new file in the templates folder to add one. Import copies configs out of an existing backup folder once, matched by each template's import_from name.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedForeground)
                    .fixedSize(horizontal: false, vertical: true)
                if model.tools.isEmpty {
                    Text("No templates yet. Open the templates folder to add one.")
                        .font(.system(size: 12))
                        .foregroundStyle(theme.mutedForeground)
                } else {
                    HStack(spacing: 12) {
                        ShadcnField(label: "", text: $query, theme: theme, placeholder: "Search tools by name or category")
                        Picker("", selection: $filter) {
                            ForEach(ToolFilter.allCases) { Text($0.rawValue).tag($0) }
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .fixedSize()
                    }
                    if visibleTools.isEmpty {
                        Text("No tools match.")
                            .font(.system(size: 12))
                            .foregroundStyle(theme.mutedForeground)
                    }
                }
                ForEach(visibleGroups) { group in
                    if showsGroupHeaders {
                        Text(group.title)
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(theme.mutedForeground)
                            .padding(.top, 4)
                    }
                    ForEach(group.tools, id: \.name) { tool in
                        toolCard(tool)
                    }
                }
                if let error = model.lastError {
                    Text(error).font(.system(size: 12)).foregroundStyle(theme.destructive)
                }
            }
            // Keeps the list clear of the scroll bar.
            .padding(.trailing, 12)
        }
        .task {
            await model.refresh()
            if let request = model.reviewRequest { openReview(request) }
        }
        .onChange(of: model.reviewRequest) { request in
            if let request { openReview(request) }
        }
        .sheet(isPresented: Binding(get: { wizard != nil }, set: { if !$0 { wizard = nil } })) {
            if let wizard { TemplateWizardView(wizard: wizard) }
        }
        .sheet(isPresented: Binding(get: { reviewing != nil }, set: { if !$0 { reviewing = nil } })) {
            if let reviewing {
                TemplateReviewView(review: reviewing, theme: theme, onApprove: {
                    Task {
                        if await model.approve(reviewing) { self.reviewing = nil }
                    }
                }, onCancel: {
                    self.reviewing = nil
                    model.cancelPendingSetup()
                })
            }
        }
        .confirmationDialog(
            "\(model.setupChoice?.tool ?? "This tool") already has its own config on this Mac",
            isPresented: Binding(
                get: { model.setupChoice != nil },
                // Every button (Escape picks Cancel) clears the choice itself.
                set: { _ in }
            ),
            titleVisibility: .visible
        ) {
            Button("Use synced config") { Task { await model.resolveSetupChoice(keepLocal: false) } }
            Button("Keep this Mac's config") { Task { await model.resolveSetupChoice(keepLocal: true) } }
            Button("Cancel", role: .cancel) { Task { await model.resolveSetupChoice(keepLocal: nil) } }
        } message: {
            Text("It differs from the synced copy at:\n"
                 + (model.setupChoice?.choices.map(\.live).joined(separator: "\n") ?? "")
                 + "\n\nThe one you don't keep is backed up next to it.")
        }
        .sheet(isPresented: Binding(get: { newProfileTool != nil }, set: { if !$0 { newProfileTool = nil } })) {
            if let tool = newProfileTool {
                NewProfileSheet(tool: tool, theme: theme, onCreate: { name, source in
                    newProfileTool = nil
                    Task { await model.setToolProfile(tool.name, profile: name, source: source) }
                }, onCancel: { newProfileTool = nil })
            }
        }
        .confirmationDialog(
            "Which config profile should this Mac use for \(model.profileChoice?.name ?? "this tool")?",
            isPresented: Binding(
                get: { model.profileChoice != nil },
                // Every button (Escape picks Cancel) clears the choice itself.
                set: { _ in }
            ),
            titleVisibility: .visible
        ) {
            ForEach(model.profileChoice?.profiles ?? [], id: \.self) { profile in
                Button(profile) { Task { await model.resolveProfileChoice(profile) } }
            }
            Button("Cancel", role: .cancel) { Task { await model.resolveProfileChoice(nil) } }
        } message: {
            Text("Each profile is a separate synced copy of this tool's config. You can switch later in Settings > Tools.")
        }
        .confirmationDialog(
            "Delete \(pendingDelete ?? "tool")?",
            isPresented: Binding(get: { pendingDelete != nil }, set: { if !$0 { pendingDelete = nil } }),
            titleVisibility: .visible
        ) {
            Button("Delete", role: .destructive) {
                if let name = pendingDelete { Task { await model.deleteTool(name) } }
                pendingDelete = nil
            }
            Button("Cancel", role: .cancel) { pendingDelete = nil }
        } message: {
            Text("Removes this tool's template on all your Macs. Its config files and synced data stay where they are.")
        }
    }

    /// Loads a template's review and shows it in a sheet.
    private func openReview(_ name: String) {
        Task { reviewing = await model.review(name) }
    }

    /// Reveals the templates directory in Finder.
    private func openTemplates() {
        let path = model.templatesDir.isEmpty ? model.client.templatesDir() : model.templatesDir
        guard !path.isEmpty else { return }
        NSWorkspace.shared.open(URL(fileURLWithPath: path, isDirectory: true))
    }

    /// Asks for a backup folder and imports it.
    private func importBackup() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.prompt = "Import"
        guard panel.runModal() == .OK, let path = panel.url?.path else { return }
        Task { await model.importFolder(path) }
    }
}

/// Sheet for a new config profile: its name, and whether it starts from this
/// Mac's current files or a copy of another profile.
private struct NewProfileSheet: View {
    let tool: ToolInfo
    var theme: Theme
    var onCreate: (String, ProfileSource) -> Void
    var onCancel: () -> Void
    @State private var name = ""
    /// "" for this Mac's files, otherwise the profile to copy.
    @State private var from = ""

    /// The typed name, trimmed.
    private var trimmed: String { name.trimmingCharacters(in: .whitespaces) }

    /// Profiles the new one can be copied from.
    private var profiles: [String] { tool.profiles.isEmpty ? ["default"] : tool.profiles }

    /// Name field, source picker and buttons.
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("New config profile for \(tool.name)")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(theme.foreground)
            ShadcnField(label: "Name", text: $name, theme: theme,
                        help: "Lowercase letters, digits, - or _, like work or personal.",
                        placeholder: "work")
            VStack(alignment: .leading, spacing: 4) {
                Text("Start from")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(theme.foreground)
                Picker("", selection: $from) {
                    Text("This Mac's current config files").tag("")
                    ForEach(profiles.filter { $0 != trimmed }, id: \.self) { profile in
                        Text("A copy of the \(profile) profile").tag(profile)
                    }
                }
                .labelsHidden()
                .pickerStyle(.radioGroup)
            }
            if profiles.contains(trimmed) {
                Text("A \(trimmed) profile already exists. Its files are replaced (the old ones are kept as backups in the store).")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.destructive)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Text("This Mac switches to the new profile. Your other Macs keep their own profile until you switch them.")
                .font(.system(size: 11))
                .foregroundStyle(theme.mutedForeground)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button("Cancel", action: onCancel)
                    .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                    .keyboardShortcut(.cancelAction)
                Button("Create") {
                    onCreate(trimmed, from.isEmpty ? .local : .clone(from: from))
                }
                .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
                .keyboardShortcut(.defaultAction)
                .disabled(trimmed.isEmpty || trimmed == from)
            }
        }
        .padding(20)
        .frame(width: 420)
        .background(theme.background)
    }
}

/// Machine name and launch at login.
private struct GeneralSection: View {
    @ObservedObject var model: AppModel
    var theme: Theme
    @State private var machine = ""

    /// Machine name field and the login toggle.
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionHeader(title: "General", detail: "Settings for this Mac only.", theme: theme)
            ShadcnField(label: "Machine name", text: $machine, theme: theme,
                        help: "Identifies this Mac. It's recorded with each sync and added to the name of conflict copies, so you can tell which Mac a change came from.")
            Toggle("Open dotsync at login", isOn: Binding(
                get: { model.launchAtLogin },
                set: { model.setLaunchAtLogin($0) }
            ))
            .font(.system(size: 13))
            .foregroundStyle(theme.foreground)
            Button("Save") {
                let poll = model.settings?.pollIntervalSecs ?? 300
                let debounce = model.settings?.debounceSecs ?? 10
                Task {
                    await model.saveSettings(
                        machineName: machine.trimmingCharacters(in: .whitespaces),
                        pollIntervalSecs: poll,
                        debounceSecs: debounce
                    )
                }
            }
            .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
            if let error = model.lastError {
                Text(error).font(.system(size: 12)).foregroundStyle(theme.destructive)
            }
        }
        .onAppear { machine = model.settings?.machineName ?? "" }
        .onChange(of: model.settings?.machineName) { name in
            machine = name ?? ""
        }
    }
}

/// Updates: current version, the automatic-check toggle and a "Check now" button.
private struct UpdatesSection: View {
    @ObservedObject var updater: Updater
    var theme: Theme

    /// Version line, toggle, check button and the result of the last check.
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionHeader(title: "Updates",
                          detail: "Dotsync checks GitHub for new releases at launch and once a day, and asks before installing one.",
                          theme: theme)
            Text("Current version: \(updater.currentVersion)")
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(theme.foreground)
            Toggle("Check for updates automatically", isOn: Binding(
                get: { updater.autoUpdate },
                set: { updater.setAutoUpdate($0) }
            ))
            .font(.system(size: 13))
            .foregroundStyle(theme.foreground)
            HStack(spacing: 8) {
                Button("Check now") { Task { await updater.checkNow() } }
                    .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                    .disabled(updater.isBusy)
                if case .available(let release) = updater.phase {
                    Button("Install \(release.tag)") { Task { await updater.installAvailable() } }
                        .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
                }
                if updater.isBusy { ProgressView().controlSize(.small) }
            }
            statusText
            if let lastCheck = updater.lastCheck {
                Text("Last checked \(lastCheck.formatted(date: .abbreviated, time: .shortened))")
                    .font(.system(size: 12))
                    .foregroundStyle(theme.mutedForeground)
            }
        }
    }

    /// One line describing the current phase.
    @ViewBuilder private var statusText: some View {
        switch updater.phase {
        case .idle:
            EmptyView()
        case .checking:
            muted("Checking for updates...")
        case .upToDate:
            muted("Dotsync is up to date.")
        case .available(let release):
            muted(release.version == updater.skippedVersion
                  ? "Version \(release.version) is available (skipped, so Dotsync won't ask about it)."
                  : "Version \(release.version) is available.")
        case .installing(let release):
            muted("Installing \(release.version). Dotsync will restart.")
        case .failed(let message):
            Text(message).font(.system(size: 12)).foregroundStyle(theme.destructive)
        }
    }

    /// Small muted status text.
    private func muted(_ text: String) -> some View {
        Text(text).font(.system(size: 12)).foregroundStyle(theme.mutedForeground)
    }
}

/// Converts the poll interval between the minutes shown in Settings and the
/// seconds the core stores.
enum PollInterval {
    /// Whole minutes for display, rounded up so a short interval never shows 0.
    static func minutesText(seconds: UInt64) -> String {
        String(max(1, (seconds + 59) / 60))
    }

    /// Seconds for whole minutes of at least 1, or nil for anything else.
    static func seconds(minutesText: String) -> UInt64? {
        guard let minutes = UInt64(minutesText.trimmingCharacters(in: .whitespaces)), minutes >= 1 else { return nil }
        return minutes * 60
    }
}
