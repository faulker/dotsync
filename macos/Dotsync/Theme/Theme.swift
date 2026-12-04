import SwiftUI

/// shadcn/ui neutral theme (`base-nova`), mapped into SwiftUI.
/// Light and dark follow the system appearance. Hex values match the
/// neutral scale used by the current shadcn tokens.
struct Theme {
    /// Active appearance.
    var scheme: ColorScheme

    /// Page and window background.
    var background: Color { scheme == .dark ? rgb(0x171717) : .white }
    /// Default text.
    var foreground: Color { scheme == .dark ? rgb(0xFAFAFA) : rgb(0x171717) }
    /// Card and panel surface.
    var card: Color { scheme == .dark ? rgb(0x262626) : .white }
    /// Floating popover surface.
    var popover: Color { scheme == .dark ? rgb(0x262626) : .white }
    /// High-emphasis button fill.
    var primary: Color { scheme == .dark ? rgb(0xE5E5E5) : rgb(0x262626) }
    /// Text on a primary fill.
    var primaryForeground: Color { scheme == .dark ? rgb(0x262626) : rgb(0xFAFAFA) }
    /// Low-emphasis fill.
    var secondary: Color { scheme == .dark ? rgb(0x404040) : rgb(0xF5F5F5) }
    /// Text on a secondary fill.
    var secondaryForeground: Color { scheme == .dark ? rgb(0xFAFAFA) : rgb(0x262626) }
    /// Helper text, timestamps, placeholders.
    var mutedForeground: Color { scheme == .dark ? rgb(0xA3A3A3) : rgb(0x737373) }
    /// Hover and selected row fill.
    var accent: Color { secondary }
    /// Text on an accent fill.
    var accentForeground: Color { secondaryForeground }
    /// Errors and destructive actions.
    var destructive: Color { scheme == .dark ? rgb(0xEF4444) : rgb(0xDC2626) }
    /// Text on a destructive fill.
    var destructiveForeground: Color { .white }
    /// Added lines in a diff.
    var diffAdded: Color { scheme == .dark ? rgb(0x22C55E).opacity(0.18) : rgb(0xDCFCE7) }
    /// Removed lines in a diff.
    var diffRemoved: Color { scheme == .dark ? rgb(0xEF4444).opacity(0.18) : rgb(0xFEE2E2) }
    /// Hairline borders and separators.
    var border: Color { scheme == .dark ? Color.white.opacity(0.10) : rgb(0xE5E5E5) }
    /// Input outline.
    var input: Color { border }
    /// Focus ring.
    var ring: Color { rgb(0xA3A3A3) }
    /// Settings sidebar surface.
    var sidebar: Color { scheme == .dark ? rgb(0x262626) : rgb(0xFAFAFA) }
    /// Settings sidebar text.
    var sidebarForeground: Color { foreground }
    /// Selected sidebar row.
    var sidebarAccent: Color { scheme == .dark ? rgb(0x404040) : rgb(0xF5F5F5) }
    /// Text on the selected sidebar row.
    var sidebarAccentForeground: Color { foreground }

    /// Cards, popovers, and inputs. shadcn `--radius` is 0.625rem.
    static let radius: CGFloat = 10
    /// Buttons. shadcn `radius-md` is 0.8 × the base radius.
    static let radiusMd: CGFloat = 8

    /// Builds a theme for the given appearance.
    init(_ scheme: ColorScheme) {
        self.scheme = scheme
    }

    /// A color from a `0xRRGGBB` value.
    private func rgb(_ hex: UInt32) -> Color {
        Color(
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255
        )
    }
}

/// Visual weight of a shadcn button.
enum ShadcnButtonKind {
    /// Filled primary action. One per surface.
    case primary
    /// Filled secondary action.
    case secondary
    /// Bordered, transparent fill.
    case outline
    /// No border, transparent until pressed.
    case ghost
    /// Destructive outline (errors, Homebrew missing).
    case destructive
}

/// shadcn button: 13pt medium label, 8pt corners, flat fill.
struct ShadcnButtonStyle: ButtonStyle {
    /// Which token pair to use.
    var kind: ShadcnButtonKind
    /// Colors for the current appearance.
    var theme: Theme

    /// The button body, faded when disabled.
    func makeBody(configuration: Configuration) -> some View {
        DimWhenDisabled { styled(configuration) }
    }

    /// The label with padding, fill and border applied.
    private func styled(_ configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .medium))
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .foregroundStyle(foreground)
            .background(configuration.isPressed ? pressedFill : fill)
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radiusMd)
                    .stroke(border, lineWidth: showsBorder ? 1 : 0)
            )
            .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMd))
            // Clear fills are not hit-testable, so make the whole pill clickable.
            .contentShape(RoundedRectangle(cornerRadius: Theme.radiusMd))
    }

    /// Resting fill.
    private var fill: Color {
        switch kind {
        case .primary: return theme.primary
        case .secondary: return theme.secondary
        case .outline, .ghost: return .clear
        case .destructive: return theme.destructive.opacity(0.12)
        }
    }

    /// Fill while the pointer is down.
    private var pressedFill: Color {
        switch kind {
        case .ghost, .outline: return theme.accent
        case .destructive: return theme.destructive.opacity(0.2)
        default: return fill.opacity(0.85)
        }
    }

    /// Label color.
    private var foreground: Color {
        switch kind {
        case .primary: return theme.primaryForeground
        case .secondary: return theme.secondaryForeground
        case .outline, .ghost: return theme.foreground
        case .destructive: return theme.destructive
        }
    }

    /// Outline and destructive buttons keep a hairline.
    private var showsBorder: Bool {
        switch kind {
        case .outline, .destructive: return true
        default: return false
        }
    }

    /// Border color.
    private var border: Color {
        kind == .destructive ? theme.destructive.opacity(0.4) : theme.border
    }
}

/// Small status pill. The word is always visible; color is not the only signal.
struct StatusBadge: View {
    /// Short status word, for example "linked" or "missing".
    var text: String
    /// Colors for the current appearance.
    var theme: Theme

    /// The pill.
    var body: some View {
        Text(text)
            .font(.system(size: 11, weight: .medium))
            .foregroundStyle(theme.secondaryForeground)
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
            .background(theme.secondary)
            .overlay(
                RoundedRectangle(cornerRadius: 6)
                    .stroke(theme.border, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 6))
    }
}

/// Flat bordered surface used for tool rows, conflicts, and settings panels.
struct ShadcnCard<Content: View>: View {
    /// Colors for the current appearance.
    var theme: Theme
    /// Card contents.
    @ViewBuilder var content: () -> Content

    /// The bordered surface.
    var body: some View {
        content()
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(theme.card)
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radius)
                    .stroke(theme.border, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: Theme.radius))
    }
}

/// Bordered single-line field matching shadcn `Input`.
struct ShadcnField: View {
    /// Label above the field. Empty hides it.
    var label: String
    /// The edited string.
    @Binding var text: String
    /// Colors for the current appearance.
    var theme: Theme
    /// When true, the field masks input (secret key).
    var secure: Bool = false
    /// Muted explanation under the field. Empty hides it.
    var help: String = ""
    /// Greyed example text inside the empty field.
    var placeholder: String = ""
    /// Fixed width for the input box. Nil stretches to the available width.
    var width: CGFloat? = nil

    /// Label plus field.
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if !label.isEmpty {
                Text(label)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(theme.foreground)
            }
            field
                .font(.system(size: 13))
                .textFieldStyle(.plain)
                .padding(8)
                .background(theme.background)
                .overlay(
                    RoundedRectangle(cornerRadius: Theme.radiusMd)
                        .stroke(theme.input, lineWidth: 1)
                )
                .frame(width: width)
            if !help.isEmpty {
                Text(help)
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedForeground)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    /// Secure or plain field.
    @ViewBuilder private var field: some View {
        if secure {
            SecureField(placeholder, text: $text)
        } else {
            TextField(placeholder, text: $text)
        }
    }
}

/// Editable dropdown styled like `ShadcnField`: type any value, or pick one of
/// `options` from the chevron menu. Picking "None" clears the field.
struct ShadcnComboField: View {
    /// Label above the field. Empty hides it.
    var label: String
    /// The edited string.
    @Binding var text: String
    /// Values offered in the menu.
    var options: [String]
    /// Colors for the current appearance.
    var theme: Theme
    /// Muted explanation under the field. Empty hides it.
    var help: String = ""
    /// Greyed example text inside the empty field.
    var placeholder: String = ""
    /// Title of the menu item that clears the field. Empty hides it.
    var noneTitle: String = "None"

    /// Label, field with its dropdown button, and help.
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if !label.isEmpty {
                Text(label)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(theme.foreground)
            }
            HStack(spacing: 4) {
                TextField(placeholder, text: $text)
                    .textFieldStyle(.plain)
                    .font(.system(size: 13))
                Menu {
                    if !noneTitle.isEmpty {
                        Button(noneTitle) { text = "" }
                        if !options.isEmpty { Divider() }
                    }
                    ForEach(options, id: \.self) { option in
                        Button {
                            text = option
                        } label: {
                            if option.caseInsensitiveCompare(text.trimmingCharacters(in: .whitespaces)) == .orderedSame {
                                Label(option, systemImage: "checkmark")
                            } else {
                                Text(option)
                            }
                        }
                    }
                } label: {
                    Image(systemName: "chevron.down")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(theme.mutedForeground)
                }
                .menuStyle(.borderlessButton)
                .menuIndicator(.hidden)
                .fixedSize()
                .help("Choose an existing value")
            }
            .padding(8)
            .background(theme.background)
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radiusMd)
                    .stroke(theme.input, lineWidth: 1)
            )
            if !help.isEmpty {
                Text(help)
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedForeground)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

/// Bordered multiline monospaced editor for scripts, styled like `ShadcnField`.
struct ShadcnTextArea: View {
    /// Label above the editor. Empty hides it.
    var label: String
    /// The edited text.
    @Binding var text: String
    /// Colors for the current appearance.
    var theme: Theme
    /// Muted explanation under the editor. Empty hides it.
    var help: String = ""
    /// Editor height.
    var height: CGFloat = 110

    /// Label, editor and help text.
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if !label.isEmpty {
                Text(label)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(theme.foreground)
            }
            TextEditor(text: $text)
                .font(.system(size: 12, design: .monospaced))
                .scrollContentBackground(.hidden)
                .padding(6)
                .frame(height: height)
                .background(theme.background)
                .overlay(
                    RoundedRectangle(cornerRadius: Theme.radiusMd)
                        .stroke(theme.input, lineWidth: 1)
                )
            if !help.isEmpty {
                Text(help)
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedForeground)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

/// Formats a Unix timestamp for muted secondary lines. `0` is "Never".
func formatUnix(_ unix: Int64) -> String {
    guard unix > 0 else { return "Never" }
    let date = Date(timeIntervalSince1970: TimeInterval(unix))
    return date.formatted(date: .abbreviated, time: .shortened)
}

/// Formats a byte size for conflict cards.
func formatBytes(_ count: UInt64) -> String {
    let clamped = Int64(min(count, UInt64(Int64.max)))
    return ByteCountFormatter.string(fromByteCount: clamped, countStyle: .file)
}

/// Fades its content when the environment says it is disabled (button styles can't read it directly).
private struct DimWhenDisabled<Content: View>: View {
    @Environment(\.isEnabled) private var isEnabled
    @ViewBuilder var content: () -> Content

    /// The content at half opacity while disabled.
    var body: some View {
        content().opacity(isEnabled ? 1 : 0.5)
    }
}
