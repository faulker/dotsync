import AppKit
import SwiftUI

/// Menu bar popover: status, sync targets, tool actions, and links to the other windows.
struct MenuContentView: View {
    @ObservedObject var model: AppModel
    @Environment(\.colorScheme) private var scheme
    @Environment(\.openWindow) private var openWindow

    /// Colors for the current appearance.
    private var theme: Theme { Theme(scheme) }
    /// Measured height of the tool cards, used to size their scroll area.
    @State private var toolListHeight: CGFloat = 0
    /// Tallest the tool list grows before it scrolls.
    private static let maxToolListHeight: CGFloat = 420

    /// Popover layout.
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            header
            if model.showsHomebrewBanner {
                homebrewBanner
            }
            if let error = model.lastError {
                Text(error)
                    .font(.system(size: 12))
                    .foregroundStyle(theme.destructive)
            }
            syncCard
            toolList
            footer
        }
        .padding(14)
        .frame(width: 380, alignment: .leading)
        .background(theme.popover)
        .task {
            await model.refresh()
            model.startWatching()
        }
    }

    /// App mark, status, and last sync time.
    private var header: some View {
        HStack(spacing: 10) {
            Image("Logo")
                .resizable()
                .frame(width: 28, height: 28)
            VStack(alignment: .leading, spacing: 2) {
                Text(model.statusText)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(theme.foreground)
                Text(model.lastSyncText)
                    .font(.system(size: 12))
                    .foregroundStyle(theme.mutedForeground)
            }
        }
    }

    /// Shown only when Homebrew is missing. Opens Terminal with the official installer.
    private var homebrewBanner: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Homebrew is not installed. Install it to add tools from templates.")
                .font(.system(size: 12))
                .foregroundStyle(theme.destructive)
            Button("Install Homebrew") { openInTerminal(model.client.installHomebrewCommand()) }
                .buttonStyle(ShadcnButtonStyle(kind: .destructive, theme: theme))
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(theme.destructive.opacity(0.08))
        .overlay(
            RoundedRectangle(cornerRadius: Theme.radius)
                .stroke(theme.destructive.opacity(0.35), lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: Theme.radius))
    }

    /// Sync controls, shown only once a target is configured: one row per
    /// target with its own Sync button, Sync all when both exist, and Pause.
    @ViewBuilder private var syncCard: some View {
        if model.targets.isEmpty {
            ShadcnCard(theme: theme) {
                HStack {
                    Text("No sync targets yet")
                        .font(.system(size: 12))
                        .foregroundStyle(theme.mutedForeground)
                    Spacer()
                    Button("Set up...") { open("settings") }
                        .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                }
            }
        } else {
            ShadcnCard(theme: theme) {
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("Sync")
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(theme.mutedForeground)
                        Spacer()
                        if model.showsSyncAll {
                            Button("Sync all") { Task { await model.syncNow() } }
                                .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
                                .disabled(model.isPaused)
                        }
                        Button(model.isPaused ? "Resume" : "Pause") {
                            Task { await model.setPaused(!model.isPaused) }
                        }
                        .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
                    }
                    ForEach(model.targets, id: \.id) { target in
                        targetRow(target)
                    }
                }
            }
        }
    }

    /// One target: kind icon, name, last result, and its own Sync button.
    private func targetRow(_ target: TargetInfo) -> some View {
        let result = model.targetStatus(target.id)
        let failed = !(result?.lastError ?? "").isEmpty
        return HStack(spacing: 8) {
            Image(systemName: target.kind == "s3" ? "cloud" : "folder")
                .foregroundStyle(theme.mutedForeground)
                .frame(width: 16)
            VStack(alignment: .leading, spacing: 1) {
                Text(target.id)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(theme.foreground)
                Text(targetSummary(result))
                    .font(.system(size: 11))
                    .foregroundStyle(failed ? theme.destructive : theme.mutedForeground)
                    .lineLimit(1)
                    .help(result?.lastError ?? "")
            }
            Spacer()
            Button("Sync") { Task { await model.syncTarget(target.id) } }
                .buttonStyle(ShadcnButtonStyle(kind: model.showsSyncAll ? .outline : .primary, theme: theme))
                .disabled(model.isPaused)
        }
    }

    /// One card per tool, with the actions that apply to it. Tools that are
    /// off (such as ones synced from another Mac) are listed under "Available".
    private var toolList: some View {
        let available = model.tools.filter { !$0.enabled }
        return VStack(alignment: .leading, spacing: 8) {
            Text("Tools")
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(theme.mutedForeground)
            if model.tools.isEmpty {
                Text("No templates yet")
                    .font(.system(size: 12))
                    .foregroundStyle(theme.mutedForeground)
            }
            // The popover sizes to its content, so the scroll area takes the cards'
            // measured height up to a cap instead of collapsing.
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(model.tools.filter(\.enabled), id: \.name) { tool in
                        toolRow(tool)
                    }
                    if !available.isEmpty {
                        Text("Available")
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(theme.mutedForeground)
                            .padding(.top, 4)
                        ForEach(available, id: \.name) { tool in
                            toolRow(tool)
                        }
                    }
                }
                .background(GeometryReader { proxy in
                    Color.clear.preference(key: ToolListHeightKey.self, value: proxy.size.height)
                })
            }
            .frame(height: min(toolListHeight, Self.maxToolListHeight))
            .onPreferenceChange(ToolListHeightKey.self) { toolListHeight = $0 }
        }
    }

    /// One tool card: name and badges on the left, actions on the right.
    private func toolRow(_ tool: ToolInfo) -> some View {
        ShadcnCard(theme: theme) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Text(tool.name)
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(theme.foreground)
                        .lineLimit(1)
                    if !tool.enabled {
                        // Badges describe a set-up tool; an available one just offers Set up.
                    } else if !tool.approved {
                        StatusBadge(text: "needs review", theme: theme)
                    } else if !tool.installed && tool.installMethod != "none" {
                        StatusBadge(text: "not installed", theme: theme)
                    }
                    if tool.enabled, tool.approved, let status = entrySummary(tool) {
                        StatusBadge(text: status, theme: theme)
                    }
                    Spacer(minLength: 4)
                    ForEach(model.actions(for: tool)) { action in
                        Button(action.title) {
                            if action == .review {
                                model.requestReview(tool.name)
                                open("settings")
                            } else {
                                Task {
                                    await model.run(action, on: tool.name)
                                    // Setup may need a review or a choice; both live in Settings.
                                    if model.reviewRequest != nil || model.setupChoice != nil { open("settings") }
                                }
                            }
                        }
                            .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                            .disabled(model.busyTool != nil)
                            .help(action.help)
                    }
                }
                if model.busyTool == tool.name, let action = model.busyAction {
                    Text(action + "...")
                        .font(.system(size: 12))
                        .foregroundStyle(theme.mutedForeground)
                }
            }
        }
    }

    /// One readable badge for a tool's entries: "synced" when all are in place,
    /// otherwise the first status that needs attention.
    private func entrySummary(_ tool: ToolInfo) -> String? {
        guard !tool.entries.isEmpty else { return nil }
        let pending = tool.entries.map(\.status).first { $0 != "linked" && $0 != "copied" }
        guard let pending else { return "synced" }
        switch pending {
        case "missing_store": return "not adopted"
        case "missing_live": return "not on this Mac"
        case "conflict": return "local differs"
        case "wrong_target": return "linked elsewhere"
        case "stale": return "update waiting"
        case "drifted": return "edited"
        default: return pending.hasPrefix("error") ? "error" : pending
        }
    }

    /// Window links and Quit.
    private var footer: some View {
        HStack(spacing: 4) {
            Button(model.conflicts.isEmpty ? "Conflicts" : "Conflicts (\(model.conflicts.count))") { open("conflicts") }
                .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
            Button("Logs") { open("logs") }
                .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
            Button("Settings") { open("settings") }
                .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
            Spacer()
            Button("Quit") { NSApplication.shared.terminate(nil) }
                .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
        }
    }

    /// One-line summary of a target's last pass.
    private func targetSummary(_ target: TargetStatus?) -> String {
        guard let target, target.lastSyncUnix > 0 else { return "Not synced yet" }
        if let error = target.lastError, !error.isEmpty { return error }
        return "\(formatUnix(target.lastSyncUnix)) · up \(target.uploaded), down \(target.downloaded)"
    }

    /// Brings the app forward and opens a named window. Menu bar apps are not active otherwise.
    private func open(_ id: String) {
        NSApp.activate(ignoringOtherApps: true)
        openWindow(id: id)
    }

    /// Runs a shell command in a new Terminal window. Used for the Homebrew installer, which needs sudo.
    private func openInTerminal(_ command: String) {
        let source = "tell application \"Terminal\" to activate\ntell application \"Terminal\" to do script \(appleScriptLiteral(command))"
        var error: NSDictionary?
        NSAppleScript(source: source)?.executeAndReturnError(&error)
    }

    /// Quotes a string as an AppleScript literal.
    private func appleScriptLiteral(_ value: String) -> String {
        let escaped = value
            .replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")
        return "\"\(escaped)\""
    }
}

/// Carries the natural height of the popover's tool cards up to their scroll area.
private struct ToolListHeightKey: PreferenceKey {
    static var defaultValue: CGFloat = 0

    /// Keeps the largest reported height.
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}
