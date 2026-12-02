import SwiftUI

/// Open sync conflicts, grouped by tool. Each file pauses until the user picks a side.
struct ConflictsView: View {
    @ObservedObject var model: AppModel
    @Environment(\.colorScheme) private var scheme

    /// Colors for the current appearance.
    private var theme: Theme { Theme(scheme) }

    /// The grouped conflict list, or an empty state.
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Conflicts")
                .font(.system(size: 18, weight: .semibold))
                .foregroundStyle(theme.foreground)
            Text("These files changed on this Mac and on another Mac since the last sync. Everything else keeps syncing. For each file, pick which version to keep.")
                .font(.system(size: 12))
                .foregroundStyle(theme.mutedForeground)
                .fixedSize(horizontal: false, vertical: true)
            if let error = model.lastError {
                Text(error).font(.system(size: 12)).foregroundStyle(theme.destructive)
            }
            if model.conflicts.isEmpty {
                Label("No conflicts. Everything is in sync.", systemImage: "checkmark.circle")
                    .font(.system(size: 13))
                    .foregroundStyle(theme.mutedForeground)
                Spacer()
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 18) {
                        ForEach(model.conflictGroups) { group in
                            groupSection(group)
                        }
                    }
                }
            }
        }
        .padding(20)
        .frame(minWidth: 680, minHeight: 420)
        .background(theme.background)
        .task { await model.refresh() }
    }

    /// One tool: header with bulk actions, then a card per file.
    private func groupSection(_ group: ConflictGroup) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(group.title)
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(theme.foreground)
                StatusBadge(text: group.conflicts.count == 1 ? "1 file" : "\(group.conflicts.count) files", theme: theme)
                Spacer()
                if group.conflicts.count > 1 {
                    Button("Keep all from this Mac") { Task { await model.resolveAll(group, resolution: .keepLocal) } }
                        .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                    Button("Keep all from other Mac") { Task { await model.resolveAll(group, resolution: .keepRemote) } }
                        .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                }
            }
            ForEach(group.conflicts, id: \.identity) { conflict in
                ConflictCard(model: model, conflict: conflict, theme: theme)
            }
        }
    }
}

/// One conflicted file: both versions side by side, a diff toggle, and the three choices.
private struct ConflictCard: View {
    @ObservedObject var model: AppModel
    let conflict: Conflict
    let theme: Theme

    @State private var showsDiff = false
    @State private var versions: ConflictVersions?
    @State private var loading = false

    /// Name of the other Mac, or a generic label when unknown.
    private var otherName: String { conflict.remoteMachine.isEmpty ? "Other Mac" : conflict.remoteMachine }

    /// The card.
    var body: some View {
        ShadcnCard(theme: theme) {
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Image(systemName: "doc.text")
                        .foregroundStyle(theme.mutedForeground)
                    Text(AppModel.fileName(of: conflict.path))
                        .font(.system(size: 13, weight: .semibold, design: .monospaced))
                        .foregroundStyle(theme.foreground)
                        .textSelection(.enabled)
                    Spacer()
                    StatusBadge(text: conflict.targetId, theme: theme)
                }
                HStack(alignment: .top, spacing: 12) {
                    side(title: "This Mac", time: conflict.localModified, size: conflict.localSize,
                         missing: conflict.localHash == nil,
                         newer: conflict.localModified > conflict.remoteModified)
                    side(title: otherName, time: conflict.remoteModified, size: conflict.remoteSize,
                         missing: conflict.remoteHash == nil,
                         newer: conflict.remoteModified > conflict.localModified)
                }
                Button {
                    showsDiff.toggle()
                    if showsDiff && versions == nil { load() }
                } label: {
                    Label(showsDiff ? "Hide differences" : "Show differences",
                          systemImage: showsDiff ? "chevron.down" : "chevron.right")
                }
                .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
                if showsDiff { diffBody }
                HStack(spacing: 8) {
                    Button("Keep this Mac") { Task { await model.resolve(conflict, resolution: .keepLocal) } }
                        .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
                        .help("Use this Mac's version everywhere")
                    Button("Keep \(otherName)") { Task { await model.resolve(conflict, resolution: .keepRemote) } }
                        .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                        .help("Replace this Mac's version with the other Mac's")
                    Button("Keep both") { Task { await model.resolve(conflict, resolution: .keepBoth) } }
                        .buttonStyle(ShadcnButtonStyle(kind: .outline, theme: theme))
                        .help("Keep this Mac's version and save the other as a separate conflict copy next to it")
                }
            }
        }
    }

    /// One side: who, when, how big, and whether it's the newer one.
    private func side(title: String, time: Int64, size: UInt64, missing: Bool, newer: Bool) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                Text(title)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(theme.foreground)
                if newer && !missing { StatusBadge(text: "newer", theme: theme) }
            }
            Text(missing ? "Deleted" : "\(formatUnix(time)) · \(formatBytes(size))")
                .font(.system(size: 12))
                .foregroundStyle(missing ? theme.destructive : theme.mutedForeground)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// The diff, a loading line, or why there is no preview.
    @ViewBuilder private var diffBody: some View {
        if loading {
            Text("Loading...").font(.system(size: 12)).foregroundStyle(theme.mutedForeground)
        } else if let versions {
            if versions.binary {
                Text("Binary or large file, no preview.")
                    .font(.system(size: 12)).foregroundStyle(theme.mutedForeground)
            } else {
                diffLines(LineDiff.lines(old: versions.remote ?? "", new: versions.local ?? ""))
            }
        }
    }

    /// Unified diff rows: red lines only on the other Mac, green lines only on this Mac.
    private func diffLines(_ rows: [LineDiff.Row]) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 12) {
                legend("- \(otherName)", color: theme.diffRemoved)
                legend("+ This Mac", color: theme.diffAdded)
            }
            ScrollView([.vertical, .horizontal]) {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                        Text(row.prefix + row.text)
                            .font(.system(size: 11, design: .monospaced))
                            .foregroundStyle(row.kind == .same ? theme.mutedForeground : theme.foreground)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 6)
                            .background(background(row.kind))
                    }
                }
                .textSelection(.enabled)
            }
            .frame(maxHeight: 260)
            .overlay(RoundedRectangle(cornerRadius: Theme.radiusMd).stroke(theme.border, lineWidth: 1))
        }
    }

    /// Small colored legend chip.
    private func legend(_ text: String, color: Color) -> some View {
        Text(text)
            .font(.system(size: 11, design: .monospaced))
            .foregroundStyle(theme.foreground)
            .padding(.horizontal, 6)
            .background(color)
            .clipShape(RoundedRectangle(cornerRadius: 4))
    }

    /// Row fill for a diff line kind.
    private func background(_ kind: LineDiff.Kind) -> Color {
        switch kind {
        case .added: return theme.diffAdded
        case .removed: return theme.diffRemoved
        case .same: return .clear
        }
    }

    /// Fetches both versions once.
    private func load() {
        loading = true
        Task {
            versions = await model.conflictVersions(conflict)
            loading = false
        }
    }
}

extension Conflict {
    /// Stable row id. Path alone can repeat across targets.
    var identity: String { "\(targetId)\n\(path)" }
}
