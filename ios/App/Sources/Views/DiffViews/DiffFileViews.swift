import SwiftUI
import VendettaKit

// MARK: The file tree

private enum FileStatus {
    static func letter(_ status: String?) -> (String, Color, String) {
        switch status {
        case "added": return ("A", Quiet.live, "added")
        case "deleted": return ("D", Quiet.alarm, "deleted")
        case "renamed": return ("R", Quiet.ready, "renamed")
        case "binary": return ("B", Quiet.muted, "binary")
        case "staged": return ("S", Quiet.live, "staged")
        case "unstaged": return ("U", Quiet.ask, "unstaged")
        case "untracked": return ("?", Quiet.ready, "untracked")
        default: return ("M", Quiet.ask, "modified")
        }
    }
}

private struct Stats: View {
    var add: Int
    var del: Int

    var body: some View {
        HStack(spacing: 4) {
            Text("+\(add)").foregroundStyle(Quiet.live)
            Text("−\(del)").foregroundStyle(Quiet.alarm)
        }
        .font(Quiet.Fonts.time)
        .monospacedDigit()
        .lineLimit(1)
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(add) added, \(del) removed")
    }
}

/// A `file_tree`: folders folded to their common path, then their files; a tap scrolls to a file.
struct UiFileTree: View {
    var key: String
    var node: JSON
    var doc: DiffDocument
    var go: (String) -> Void
    @State private var folded: Set<String> = []

    /// A tree this long scrolls in a box of its own, so the diffs stay near.
    static let long = 40

    var body: some View {
        let rows = doc.treeRows(key)
        let shown = rows.filter { row in !folded.contains { row.key != $0 && row.key.hasPrefix($0) } }
        let list = LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(shown) { row in treeRow(row) }
        }
        VStack(alignment: .leading, spacing: 0) {
            Text(node["label"].string ?? "Files").font(Quiet.Fonts.section).foregroundStyle(Quiet.muted)
                .padding(.bottom, 4)
            if rows.count > Self.long {
                ScrollView { list }.frame(height: 320)
            } else {
                list
            }
        }
        .padding(.horizontal, 16)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("diff-tree")
    }

    @ViewBuilder
    private func treeRow(_ row: FileTreeRow) -> some View {
        if let file = row.file {
            let (letter, tone, word) = FileStatus.letter(file.status)
            Button {
                Haptics.select()
                if let key = file.node { go(key) }
            } label: {
                HStack(spacing: 8) {
                    Text(letter).font(Quiet.Fonts.count).foregroundStyle(tone).frame(width: 14)
                        .accessibilityLabel(word)
                    Text(row.name).font(Quiet.Fonts.rowSecondary).foregroundStyle(Quiet.ink).lineLimit(1).truncationMode(.middle)
                    Spacer(minLength: 8)
                    Stats(add: file.add, del: file.del)
                }
                .padding(.leading, CGFloat(row.depth) * 14)
                .frame(minHeight: 30)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(file.node == nil)
            .accessibilityIdentifier("diff-tree-file-\(file.path)")
        } else {
            let closed = folded.contains(row.key)
            Button {
                Haptics.select()
                if closed { folded.remove(row.key) } else { folded.insert(row.key) }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: closed ? "chevron.right" : "chevron.down").font(.caption2.weight(.semibold))
                        .foregroundStyle(Quiet.faint).frame(width: 14)
                    Image(systemName: "folder").font(.caption).foregroundStyle(Quiet.muted)
                    Text(row.name).font(Quiet.Fonts.rowSecondary).foregroundStyle(Quiet.ink2).lineLimit(1).truncationMode(.middle)
                    Spacer(minLength: 0)
                }
                .padding(.leading, CGFloat(row.depth) * 14)
                .frame(minHeight: 30)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(closed ? "Unfold" : "Fold") \(row.name)")
            .accessibilityIdentifier("diff-tree-folder-\(row.key)")
        }
    }
}

// MARK: Files

/// A row under a file's header.
private enum FileRow: Identifiable, Hashable {
    case thread(String)
    case fileNote
    case hunkHead(String)
    case line(String, Int)
    case pair(String, Int)
    case loading
    case failed
    case empty
    case node(String)
    case actions

    var id: String {
        switch self {
        case .thread(let key): return "t|\(key)"
        case .fileNote: return "note"
        case .hunkHead(let key): return "h|\(key)"
        case .line(let key, let index): return "l|\(key)|\(index)"
        case .pair(let key, let index): return "p|\(key)|\(index)"
        case .loading: return "loading"
        case .failed: return "failed"
        case .empty: return "empty"
        case .node(let key): return "n|\(key)"
        case .actions: return "actions"
        }
    }
}

private let reasons = ["lockfile": "Lockfile", "generated": "Generated", "large": "Large", "binary": "Binary"]

/// One file: its header, which stays at the top while its lines pass, and its rows.
struct DiffFileSection: View {
    @Environment(AppModel.self) private var model
    var key: String
    var doc: DiffDocument
    var split: Bool
    var marks: Bool

    var body: some View {
        Section {
            ForEach(rows) { row in
                rowView(row)
            }
        } header: {
            DiffFileHeader(key: key, doc: doc, marks: marks)
        }
    }

    private var rows: [FileRow] {
        let node = doc.node(key)
        var rows: [FileRow] = doc.looseThreads(key).map(FileRow.thread)
        if marks, let editing = doc.editing, editing.node == key, editing.line == nil { rows.append(.fileNote) }
        guard doc.isOpen(key) else { return rows }
        let hunks = doc.hunks(of: key)
        for hunk in hunks {
            if doc.node(hunk)["header"].string.map({ !$0.isEmpty }) == true { rows.append(.hunkHead(hunk)) }
            if split {
                let count = doc.read(hunk).split.count
                rows += (0..<count).map { FileRow.pair(hunk, $0) }
            } else {
                rows += doc.lines(hunk).indices.map { FileRow.line(hunk, $0) }
            }
        }
        if hunks.isEmpty {
            if doc.waiting(key), doc.page.read(key).actions.contains(where: { $0.item == 0 }) {
                rows.append(doc.loads[key] == .failed ? .failed : .loading)
            } else {
                rows.append(.empty)
            }
        }
        for child in doc.page.keys(node) where !["diff_hunk", "thread"].contains(doc.node(child)["kind"].string ?? "") {
            if doc.page.read(child).drawable { rows.append(.node(child)) }
        }
        let extra = doc.page.read(key).actions.filter { !(node["lazy"] == true && $0.item == 0) }
        if doc.page.read(key).on != nil || !extra.isEmpty { rows.append(.actions) }
        return rows
    }

    @ViewBuilder
    private func rowView(_ row: FileRow) -> some View {
        switch row {
        case .thread(let thread):
            UiThread(key: thread, node: doc.node(thread)).padding(.horizontal, 12).padding(.vertical, 6)
        case .fileNote:
            if let mark = UiMark(doc.page.nodes[key]) { NoteComposer(doc: doc, mark: mark).padding(12) }
        case .hunkHead(let hunk):
            Text(doc.node(hunk)["header"].string ?? "")
                .font(.system(.caption, design: .monospaced))
                .foregroundStyle(Quiet.muted)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 12)
                .padding(.vertical, 5)
                .background(Quiet.paper2)
        case .line(let hunk, let index):
            UnifiedLine(doc: doc, hunk: hunk, index: index, marks: marks)
        case .pair(let hunk, let index):
            SplitLine(doc: doc, hunk: hunk, index: index, marks: marks)
        case .loading:
            HStack(spacing: 8) {
                ProgressView()
                Text("Loading the diff…").font(Quiet.Fonts.meta).foregroundStyle(Quiet.muted)
            }
            .padding(12)
            .onAppear { doc.load(key, model: model) }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("diff-loading-\(key)")
        case .failed:
            Button(doc.page.read(key).actions.first?.label ?? "Load diff") {
                doc.loads[key] = nil
                doc.load(key, model: model)
            }
            .font(Quiet.Fonts.rowSecondary)
            .padding(12)
        case .empty:
            Text(doc.node(key)["status"] == "binary" ? "Binary file: no lines to show." : "No lines to show here.")
                .font(Quiet.Fonts.meta).foregroundStyle(Quiet.faint).padding(12)
        case .node(let child):
            UiText(node: doc.node(child)).padding(.horizontal, 12).padding(.vertical, 6)
        case .actions:
            FileActions(key: key, doc: doc).padding(12)
        }
    }
}

/// A file's own buttons: what opens what is not inline, and the plugin's other actions.
private struct FileActions: View {
    @Environment(AppModel.self) private var model
    var key: String
    var doc: DiffDocument

    var body: some View {
        let node = doc.node(key)
        HStack(spacing: 8) {
            if let on = doc.page.read(key).on {
                Button("Open the whole file") { model.follow(on, plugin: doc.plugin) }
                    .buttonStyle(.bordered)
            }
            ForEach(doc.page.read(key).actions.filter { !(node["lazy"] == true && $0.item == 0) }) { action in
                Button(action.label) { Task { await model.uiAction(doc.plugin, node: key, page: doc.pageID, item: action.item) } }
                    .buttonStyle(.bordered)
            }
        }
        .font(Quiet.Fonts.rowSecondary)
    }
}

/// A file's header: open or closed, its status and path (the old one first
/// when renamed), its marks' numbers, why it starts closed, its counts, and
/// a button to comment on the whole file.
private struct DiffFileHeader: View {
    @Environment(AppModel.self) private var model
    var key: String
    var doc: DiffDocument
    var marks: Bool

    var body: some View {
        let node = doc.node(key)
        let open = doc.isOpen(key)
        let path = node["path"].string ?? ""
        let (letter, tone, word) = FileStatus.letter(node["status"].string)
        let pins = marks ? doc.drafts(model).enumerated().filter { $0.element.node == key } : []
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Button {
                    doc.toggle(key)
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: open ? "chevron.down" : "chevron.right")
                            .font(.caption.weight(.semibold)).foregroundStyle(Quiet.faint).frame(width: 12)
                        Text(letter).font(Quiet.Fonts.count).foregroundStyle(tone).accessibilityLabel(word)
                        pathText(node, path)
                        Spacer(minLength: 4)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(open ? "Collapse" : "Expand") \(path)")
                .accessibilityIdentifier("diff-file-\(key)")
                ForEach(pins, id: \.element.id) { number, draft in
                    Button {
                        doc.edit(draft.id, model: model)
                    } label: {
                        MarkNumber(number: number + 1)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Mark \(number + 1)")
                }
                if let reason = node["reason"].string.flatMap({ reasons[$0] }) {
                    Text(reason).font(Quiet.Fonts.chip).foregroundStyle(Quiet.muted)
                        .padding(.horizontal, 6).padding(.vertical, 1)
                        .overlay(RoundedRectangle(cornerRadius: 4, style: .continuous).strokeBorder(Quiet.rule2))
                        .accessibilityIdentifier("diff-reason-\(key)")
                }
                Stats(add: node["add"].int ?? 0, del: node["del"].int ?? 0)
                if marks, UiMark(node) != nil {
                    Button {
                        doc.markNode(key)
                    } label: {
                        Image(systemName: "text.bubble").font(.subheadline).foregroundStyle(Quiet.ink2)
                            .frame(width: 32, height: 32).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Comment on \(path)")
                    .accessibilityIdentifier("diff-comment-\(key)")
                }
            }
            .padding(.leading, 12)
            .padding(.trailing, 6)
            .frame(minHeight: 42)
            Hairline()
        }
        .background(Quiet.paper)
        .overlay(alignment: .top) { Hairline() }
    }

    /// Cut from its start, so a long path keeps its file's name.
    private func pathText(_ node: JSON, _ path: String) -> some View {
        var text = AttributedString()
        if let old = node["old_path"].string, !old.isEmpty {
            var before = AttributedString(old)
            before.foregroundColor = Quiet.muted
            text += before
            var arrow = AttributedString(" → ")
            arrow.foregroundColor = Quiet.faint
            text += arrow
        }
        var name = AttributedString(path)
        name.foregroundColor = Quiet.ink
        text += name
        return Text(text).font(.system(.footnote, design: .monospaced).weight(.medium)).lineLimit(1).truncationMode(.head)
    }
}

// MARK: Threads

/// A `thread`: the owner's note and the agent's replies on a line or file; dimmed when outdated.
struct UiThread: View {
    var key: String
    var node: JSON

    var body: some View {
        let state = node["state"].string ?? "open"
        let word = ["addressed": "Addressed", "outdated": "Outdated"][state]
        let number = node["number"].int
        let kicker = node["kicker"].string ?? ""
        VStack(alignment: .leading, spacing: 8) {
            if number != nil || word != nil || !kicker.isEmpty {
                HStack(spacing: 6) {
                    if let number { MarkNumber(number: number) }
                    if let word {
                        Text(word).font(Quiet.Fonts.kicker).foregroundStyle(state == "addressed" ? Quiet.live : Quiet.muted)
                    }
                    if !kicker.isEmpty {
                        Text(kicker).font(Quiet.Fonts.meta).foregroundStyle(Quiet.muted).lineLimit(2)
                    }
                }
            }
            ForEach(Array((node["items"].array ?? []).enumerated()), id: \.offset) { _, item in
                if let text = item["text"].string {
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text(item["who"] == "agent" ? "Agent" : "You").font(Quiet.Fonts.meta.weight(.semibold))
                                .foregroundStyle(Quiet.ink2)
                            if let ms = item["time"].number {
                                Text(Spans.ago(Date(timeIntervalSince1970: ms / 1000))).font(Quiet.Fonts.time).foregroundStyle(Quiet.faint)
                            }
                        }
                        Text(text).font(Quiet.Fonts.rowSecondary).foregroundStyle(Quiet.ink)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Quiet.paper2, in: RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius, style: .continuous))
        .opacity(state == "outdated" ? 0.6 : 1)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(number.map { "Comment \($0)" } ?? "Comment")\(word.map { ", \($0.lowercased())" } ?? "")")
        .accessibilityIdentifier("diff-thread-\(key)")
    }
}
