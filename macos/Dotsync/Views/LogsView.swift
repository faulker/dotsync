import SwiftUI

/// Recent sync events, filtered by level.
struct LogsView: View {
    @ObservedObject var model: AppModel
    @Environment(\.colorScheme) private var scheme

    /// Colors for the current appearance.
    private var theme: Theme { Theme(scheme) }

    /// Filter and the event list.
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Logs")
                    .font(.system(size: 18, weight: .semibold))
                    .foregroundStyle(theme.foreground)
                Spacer()
                Picker("Level", selection: Binding(
                    get: { model.logLevel },
                    set: { level in Task { await model.setLogLevel(level) } }
                )) {
                    Text("Info").tag(LogLevel.info)
                    Text("Warn").tag(LogLevel.warn)
                    Text("Error").tag(LogLevel.error)
                }
                .pickerStyle(.segmented)
                .frame(width: 220)
            }
            if let error = model.lastError {
                Text(error).font(.system(size: 12)).foregroundStyle(theme.destructive)
            }
            if model.logs.isEmpty {
                Text("No log events at this level")
                    .font(.system(size: 13))
                    .foregroundStyle(theme.mutedForeground)
                Spacer()
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(model.logs.enumerated()), id: \.offset) { _, event in
                            logRow(event)
                        }
                    }
                }
            }
        }
        .padding(20)
        .frame(minWidth: 560, minHeight: 360)
        .background(theme.background)
        .task { await model.loadLogs() }
    }

    /// One event: level, message, and a muted time line.
    private func logRow(_ event: LogEvent) -> some View {
        ShadcnCard(theme: theme) {
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    StatusBadge(text: levelName(event.level), theme: theme)
                    Text(event.message)
                        .font(.system(size: 13))
                        .foregroundStyle(theme.foreground)
                }
                Text(secondaryLine(event))
                    .font(.system(size: 12))
                    .foregroundStyle(theme.mutedForeground)
            }
        }
    }

    /// Level word shown in the badge.
    private func levelName(_ level: LogLevel) -> String {
        switch level {
        case .info: return "info"
        case .warn: return "warn"
        case .error: return "error"
        }
    }

    /// Time, target, and path on the muted line.
    private func secondaryLine(_ event: LogEvent) -> String {
        var parts = [formatUnix(event.tsUnix)]
        if let target = event.target, !target.isEmpty { parts.append(target) }
        if let path = event.path, !path.isEmpty { parts.append(path) }
        return parts.joined(separator: " · ")
    }
}
