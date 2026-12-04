import AppKit
import SwiftUI

/// Menu bar popover: status, sync targets, tool actions, and links to the other windows.
struct MenuContentView: View {
    @ObservedObject var model: AppModel
    @Environment(\.colorScheme) private var scheme
    @Environment(\.openWindow) private var openWindow

    /// Colors for the current appearance.
    private var theme: Theme { Theme(scheme) }
    /// Collapsed tool groups (category keys and "available"), one per line.
    @AppStorage("menu.collapsedToolGroups") private var collapsedStorage = ""

    /// Approximate height of one tool card plus the gap after it.
    private static let toolRowHeight: CGFloat = 76
    /// Approximate height of a group header plus the gap after it.
    private static let groupHeaderHeight: CGFloat = 28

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
            await model.checkForUpdates()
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

    /// Tallest the tool list grows before it scrolls: at most 520 points, and
    /// small enough that the whole popover stays on screen.
    private var maxToolListHeight: CGFloat {
        let screen = NSScreen.main?.visibleFrame.height ?? 800
        return max(220, min(520, screen - 340))
    }

    /// Group keys the user collapsed.
    private var collapsed: Set<String> {
        Set(collapsedStorage.split(separator: "\n").map(String.init))
    }

    /// Collapses or expands one group.
    private func toggleGroup(_ key: String) {
        var next = collapsed
        if next.contains(key) { next.remove(key) } else { next.insert(key) }
        collapsedStorage = next.sorted().joined(separator: "\n")
    }

    /// Storage key for an enabled-tools category group.
    private func groupKey(_ group: ToolGroup) -> String { "category:" + group.category.lowercased() }

    /// One card per tool, with the actions that apply to it. Set-up tools are
    /// grouped by category when any template has one; tools that are off (such
    /// as ones synced from another Mac) are listed under "Available".
    ///
    /// A MenuBarExtra window sizes itself to its content, so a long list is put
    /// in a scroll area with a fixed height. The height comes from the row count
    /// rather than a measured layout, so it can never grow past the cap.
    private var toolList: some View {
        let enabled = model.tools.filter(\.enabled)
        let available = model.tools.filter { !$0.enabled }
        let grouped = ToolGroup.hasCategories(model.tools)
        let groups = grouped ? ToolGroup.make(enabled) : [ToolGroup(category: "", tools: enabled)]
        let cap = maxToolListHeight
        let scrolls = estimatedHeight(groups: groups, grouped: grouped, available: available) > cap
        return VStack(alignment: .leading, spacing: 8) {
            Text("Tools")
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(theme.mutedForeground)
            if model.tools.isEmpty {
                Text("No templates yet")
                    .font(.system(size: 12))
                    .foregroundStyle(theme.mutedForeground)
            } else if scrolls {
                ScrollView {
                    toolCards(groups: groups, grouped: grouped, available: available)
                        .padding(.trailing, 10)
                }
                .frame(height: cap)
            } else {
                toolCards(groups: groups, grouped: grouped, available: available)
            }
        }
    }

    /// Rough natural height of the tool cards, used only to decide when to scroll.
    private func estimatedHeight(groups: [ToolGroup], grouped: Bool, available: [ToolInfo]) -> CGFloat {
        let hidden = collapsed
        var height: CGFloat = 0
        for group in groups {
            if grouped { height += Self.groupHeaderHeight }
            if !grouped || !hidden.contains(groupKey(group)) {
                height += CGFloat(group.tools.count) * Self.toolRowHeight
            }
        }
        if !available.isEmpty {
            height += Self.groupHeaderHeight + 4
            if !hidden.contains("available") { height += CGFloat(available.count) * Self.toolRowHeight }
        }
        if model.busyTool != nil { height += 20 }
        return height
    }

    /// The tool cards under their group headers.
    private func toolCards(groups: [ToolGroup], grouped: Bool, available: [ToolInfo]) -> some View {
        let hidden = collapsed
        return VStack(alignment: .leading, spacing: 8) {
            ForEach(groups) { group in
                if grouped {
                    groupHeader(group.title, count: group.tools.count, key: groupKey(group))
                }
                if !grouped || !hidden.contains(groupKey(group)) {
                    ForEach(group.tools, id: \.name) { tool in
                        toolRow(tool)
                    }
                }
            }
            if !available.isEmpty {
                groupHeader("Available", count: available.count, key: "available")
                    .padding(.top, 4)
                if !hidden.contains("available") {
                    ForEach(available, id: \.name) { tool in
                        toolRow(tool)
                    }
                }
            }
        }
    }

    /// A clickable header that collapses or expands its group.
    private func groupHeader(_ title: String, count: Int, key: String) -> some View {
        let isCollapsed = collapsed.contains(key)
        return Button { toggleGroup(key) } label: {
            HStack(spacing: 5) {
                Image(systemName: isCollapsed ? "chevron.right" : "chevron.down")
                    .font(.system(size: 9, weight: .semibold))
                    .frame(width: 10)
                Text(title)
                    .font(.system(size: 12, weight: .medium))
                Text("\(count)")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedForeground.opacity(0.8))
                Spacer()
            }
            .foregroundStyle(theme.mutedForeground)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(isCollapsed ? "Show \(title)" : "Hide \(title)")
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
                                    if model.reviewRequest != nil || model.setupChoice != nil || model.profileChoice != nil {
                                        open("settings")
                                    }
                                }
                            }
                        }
                            .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                            .disabled(model.busyTool != nil)
                            .help(action.help)
                    }
                }
                if let activity = AppModel.activityText(tool) {
                    Text(activity)
                        .font(.system(size: 11))
                        .foregroundStyle(theme.mutedForeground)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .help(activity)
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

    /// Closes the menu bar popover, opens a named window and puts it in front
    /// with keyboard focus. Menu bar apps are not active otherwise.
    private func open(_ id: String) {
        let popover = WindowFocus.menuBarPanel()
        NSApp.activate(ignoringOtherApps: true)
        openWindow(id: id)
        popover?.close()
        // The window may only exist after this run loop turn.
        DispatchQueue.main.async { WindowFocus.focus(id: id) }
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

/// Finds and focuses the app's windows from outside SwiftUI.
enum WindowFocus {
    /// The visible menu bar popover panel, if any.
    @MainActor static func menuBarPanel() -> NSWindow? {
        NSApp.windows.first { window in
            window.isVisible && (window is NSPanel || String(describing: type(of: window)).contains("MenuBarExtra"))
                && !window.styleMask.contains(.titled)
        }
    }

    /// Brings the SwiftUI window with scene id `id` to the front as the key window.
    @MainActor static func focus(id: String) {
        let match = NSApp.windows.first { window in
            window.styleMask.contains(.titled) && (window.identifier?.rawValue.hasPrefix(id) ?? false)
        } ?? NSApp.windows.first { $0.styleMask.contains(.titled) && $0.title.lowercased() == id.lowercased() }
        guard let window = match else { return }
        NSApp.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
        window.orderFrontRegardless()
    }
}
