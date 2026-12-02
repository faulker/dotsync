import Foundation

/// A small line-based unified diff for conflict previews, built on
/// Swift's `CollectionDifference`.
enum LineDiff {
    /// What happened to a line.
    enum Kind: Equatable {
        case same, added, removed
    }

    /// One output line.
    struct Row: Equatable {
        let kind: Kind
        let text: String

        /// Unified diff marker for the row.
        var prefix: String {
            switch kind {
            case .same: return "  "
            case .added: return "+ "
            case .removed: return "- "
            }
        }
    }

    /// Diff rows turning `old` into `new`, in reading order. Removals come
    /// before the additions that replace them.
    static func lines(old: String, new: String) -> [Row] {
        let a = split(old)
        let b = split(new)
        let diff = b.difference(from: a)
        var removed = Set<Int>()
        var inserted = Set<Int>()
        for change in diff {
            switch change {
            case .remove(let offset, _, _): removed.insert(offset)
            case .insert(let offset, _, _): inserted.insert(offset)
            }
        }
        var rows: [Row] = []
        var i = 0
        var j = 0
        while i < a.count || j < b.count {
            if i < a.count && removed.contains(i) {
                rows.append(Row(kind: .removed, text: a[i]))
                i += 1
            } else if j < b.count && inserted.contains(j) {
                rows.append(Row(kind: .added, text: b[j]))
                j += 1
            } else if i < a.count && j < b.count {
                rows.append(Row(kind: .same, text: a[i]))
                i += 1
                j += 1
            } else {
                break
            }
        }
        return rows
    }

    /// Lines of `text`; empty text has no lines.
    private static func split(_ text: String) -> [String] {
        text.isEmpty ? [] : text.components(separatedBy: "\n")
    }
}
