import SwiftUI

/// Sheet showing what a new or changed template would do on this Mac, so the
/// user can approve it before dotsync runs any of its commands.
struct TemplateReviewView: View {
    let review: TemplateReview
    let theme: Theme
    let onApprove: () -> Void
    let onCancel: () -> Void

    /// Commands first, then paths, then the full template text.
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Review \(review.name)")
                    .font(.system(size: 18, weight: .semibold))
                    .foregroundStyle(theme.foreground)
                Text("This template is new on this Mac or was changed, possibly on another Mac. Nothing in it runs until you approve it here. Only approve it if you recognize the commands and paths below.")
                    .font(.system(size: 12))
                    .foregroundStyle(theme.mutedForeground)
                    .fixedSize(horizontal: false, vertical: true)
            }
            section("Runs on this Mac") {
                if review.commands.isEmpty {
                    Text("Nothing").font(.system(size: 12)).foregroundStyle(theme.mutedForeground)
                }
                ForEach(review.commands, id: \.self) { command in
                    Label {
                        Text(command).font(.system(size: 12, design: .monospaced)).textSelection(.enabled)
                    } icon: {
                        Image(systemName: "terminal").foregroundStyle(theme.destructive)
                    }
                    .foregroundStyle(theme.foreground)
                }
            }
            section("Links or copies these paths") {
                if review.livePaths.isEmpty {
                    Text("None").font(.system(size: 12)).foregroundStyle(theme.mutedForeground)
                }
                ForEach(review.livePaths, id: \.self) { path in
                    Text(path)
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(theme.foreground)
                        .textSelection(.enabled)
                }
            }
            section("Full template") {
                ScrollView {
                    Text(review.text)
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(theme.foreground)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(8)
                }
                .frame(height: 160)
                .overlay(RoundedRectangle(cornerRadius: Theme.radiusMd).stroke(theme.border, lineWidth: 1))
            }
            HStack {
                Spacer()
                Button("Not now", action: onCancel)
                    .buttonStyle(ShadcnButtonStyle(kind: .ghost, theme: theme))
                Button("Approve on this Mac", action: onApprove)
                    .buttonStyle(ShadcnButtonStyle(kind: .primary, theme: theme))
            }
        }
        .padding(20)
        .frame(width: 560)
        .background(theme.background)
    }

    /// A small titled group.
    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(theme.mutedForeground)
            content()
        }
    }
}
