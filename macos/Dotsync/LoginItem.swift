import Foundation
import ServiceManagement

/// Launch-at-login control, so the view model can be tested without touching the real login item.
protocol LoginItemControlling: AnyObject {
    /// Whether the app is registered to open at login.
    var isEnabled: Bool { get }
    /// Registers or unregisters the login item.
    func setEnabled(_ enabled: Bool) throws
}

/// Live login item via `SMAppService.mainApp`.
final class SystemLoginItem: LoginItemControlling {
    /// Reads the current ServiceManagement status.
    var isEnabled: Bool { SMAppService.mainApp.status == .enabled }

    /// Registers or unregisters this app. Throws when macOS refuses.
    func setEnabled(_ enabled: Bool) throws {
        if enabled {
            try SMAppService.mainApp.register()
        } else {
            try SMAppService.mainApp.unregister()
        }
    }
}
