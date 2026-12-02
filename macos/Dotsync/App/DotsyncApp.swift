import AppKit
import SwiftUI

/// App entry point: a menu bar item with a popover, plus Settings, Logs and Conflicts windows.
@main
struct DotsyncApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    // @State, not @StateObject: the App must not observe the model. Observing it re-runs
    // `body` on every status change, which makes SwiftUI tear down and re-add the menu
    // bar item. Only the views below observe it.
    @State private var model: AppModel
    @State private var updater: Updater

    /// Builds the model and updater and hands them to the app delegate.
    init() {
        let model = AppModel(client: DotsyncApp.makeClient())
        let updater = Updater()
        _model = State(initialValue: model)
        _updater = State(initialValue: updater)
        AppDelegate.model = model
        AppDelegate.updater = updater
    }

    /// Builds the live core client, falling back to an unavailable client that reports the error.
    private static func makeClient() -> CoreClient {
        do {
            return try LiveCoreClient()
        } catch {
            return FailedCoreClient(message: String(describing: error))
        }
    }

    /// The scene graph: menu bar popover and the three windows.
    var body: some Scene {
        MenuBarExtra {
            MenuContentView(model: model)
        } label: {
            MenuBarIcon(model: model)
        }
        .menuBarExtraStyle(.window)

        // A plain Window rather than a Settings scene: macOS 14+ ignores the
        // showSettingsWindow: selector, so a menu bar app can't open Settings scenes reliably.
        Window("Settings", id: "settings") {
            SettingsView(model: model, updater: updater)
        }
        .defaultSize(width: 760, height: 560)

        Window("Logs", id: "logs") {
            LogsView(model: model)
        }

        Window("Conflicts", id: "conflicts") {
            ConflictsView(model: model)
        }
    }
}

/// Status item image. Observes the model on its own so icon changes only redraw this view.
struct MenuBarIcon: View {
    @ObservedObject var model: AppModel

    /// The dotsync mark when idle and clean; an SF Symbol for every other state.
    var body: some View {
        if model.usesBrandIcon {
            Image("MenuBarIcon")
        } else {
            Image(systemName: model.iconName)
        }
    }
}

/// App delegate. Shows the app in the Dock and Cmd+Tab while a window is open, and
/// when `DOTSYNC_PREVIEW=1` opens one plain window per view for screenshots.
final class AppDelegate: NSObject, NSApplicationDelegate {
    /// The app model, set from `DotsyncApp.init` before launch finishes.
    static var model: AppModel?
    /// The updater, set from `DotsyncApp.init` before launch finishes.
    static var updater: Updater?

    /// Starts tracking windows and the updater, then shows the preview windows for a screenshot run.
    func applicationDidFinishLaunching(_ notification: Notification) {
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(windowsChanged(_:)),
                           name: NSWindow.didBecomeKeyNotification, object: nil)
        center.addObserver(self, selector: #selector(windowsChanged(_:)),
                           name: NSWindow.willCloseNotification, object: nil)

        // Debug builds (local dev and the test host) never update themselves, so a
        // dev build in macos/build is not replaced by a release.
        #if !DEBUG
        if ProcessInfo.processInfo.environment["DOTSYNC_PREVIEW"] != "1" {
            Task { @MainActor in Self.updater?.start() }
        }
        #endif

        guard ProcessInfo.processInfo.environment["DOTSYNC_PREVIEW"] == "1",
              let model = Self.model else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) {
            Self.present("Popover", MenuContentView(model: model), NSSize(width: 380, height: 560))
            Self.present("Settings", SettingsView(model: model, updater: Self.updater ?? Updater()), NSSize(width: 760, height: 560))
            Self.present("Logs", LogsView(model: model), NSSize(width: 640, height: 420))
            Self.present("Conflicts", ConflictsView(model: model), NSSize(width: 720, height: 460))
            NSApp.activate(ignoringOtherApps: true)
        }
    }

    /// Switches to a regular app (Dock + Cmd+Tab) while any app window is open, and back
    /// to a menu-bar-only accessory app once the last one closes.
    @objc private func windowsChanged(_ notification: Notification) {
        let closing = notification.name == NSWindow.willCloseNotification ? notification.object as? NSWindow : nil
        let open = NSApp.windows.filter { $0 !== closing && $0.isVisible }
        let wanted: NSApplication.ActivationPolicy = Self.needsDockPresence(open) ? .regular : .accessory
        guard NSApp.activationPolicy() != wanted else { return }
        NSApp.setActivationPolicy(wanted)
        if wanted == .regular {
            // LSUIElement apps never load their icon, so Dock and Cmd+Tab show a generic one.
            NSApp.applicationIconImage = NSImage(named: "AppIcon")
            NSApp.activate(ignoringOtherApps: true)
        }
    }

    /// True when any of `windows` is a real app window. The menu bar popover is an
    /// NSPanel and the status item lives in an untitled window, so both are ignored.
    static func needsDockPresence(_ windows: [NSWindow]) -> Bool {
        windows.contains { $0.styleMask.contains(.titled) && !($0 is NSPanel) }
    }

    /// Puts one SwiftUI view in a titled window.
    private static func present<V: View>(_ title: String, _ view: V, _ size: NSSize) {
        let window = NSWindow(contentViewController: NSHostingController(rootView: view))
        window.title = title
        window.setContentSize(size)
        window.styleMask = [.titled, .closable, .miniaturizable, .resizable]
        window.makeKeyAndOrderFront(nil)
    }
}
