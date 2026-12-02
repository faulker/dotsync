import Foundation

/// Receives engine callbacks (arbitrary threads) and forwards them to the main actor via closures.
final class ObserverBridge: SyncObserver, @unchecked Sendable {
    private let statusHandler: @MainActor (EngineStatus) -> Void
    private let logHandler: @MainActor (LogEvent) -> Void
    private let conflictHandler: @MainActor (Conflict) -> Void

    /// Stores the main-actor handlers to invoke for each event kind.
    init(
        onStatus: @escaping @MainActor (EngineStatus) -> Void,
        onLog: @escaping @MainActor (LogEvent) -> Void = { _ in },
        onConflict: @escaping @MainActor (Conflict) -> Void = { _ in }
    ) {
        statusHandler = onStatus
        logHandler = onLog
        conflictHandler = onConflict
    }

    /// Engine status changed.
    func onStatus(status: EngineStatus) {
        let handler = statusHandler
        Task { @MainActor in handler(status) }
    }

    /// A log event was emitted.
    func onLog(event: LogEvent) {
        let handler = logHandler
        Task { @MainActor in handler(event) }
    }

    /// A new conflict was detected.
    func onConflict(conflict: Conflict) {
        let handler = conflictHandler
        Task { @MainActor in handler(conflict) }
    }
}
