import AppKit
import XCTest
@testable import Dotsync

/// Tests for when the app shows itself in the Dock and Cmd+Tab.
@MainActor
final class AppDelegateTests: XCTestCase {
    /// Builds an off-screen window with the given style, never shown.
    private func window(_ style: NSWindow.StyleMask) -> NSWindow {
        NSWindow(contentRect: .zero, styleMask: style, backing: .buffered, defer: true)
    }

    /// No windows means menu bar only.
    func testNoWindowsStaysAccessory() {
        XCTAssertFalse(AppDelegate.needsDockPresence([]))
    }

    /// A titled window such as Settings or Logs puts the app in the Dock and Cmd+Tab.
    func testTitledWindowNeedsDock() {
        XCTAssertTrue(AppDelegate.needsDockPresence([window([.titled, .closable])]))
    }

    /// The menu bar popover (a panel) and the untitled status item window do not count.
    func testPanelsAndUntitledWindowsAreIgnored() {
        let panel = NSPanel(contentRect: .zero, styleMask: [.titled, .nonactivatingPanel], backing: .buffered, defer: true)
        XCTAssertFalse(AppDelegate.needsDockPresence([panel, window([.borderless])]))
    }

    /// The delegate sets the Dock and Cmd+Tab icon from this asset, so it must resolve.
    func testAppIconAssetLoads() {
        XCTAssertNotNil(NSImage(named: "AppIcon"))
    }
}
