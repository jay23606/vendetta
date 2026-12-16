import Foundation

// Plugin page elements for code changes (docs/dev/plugin-ui-diffs.md): a
// segmented control between views, a file tree sent in parts, hunks numbered
// and paired side by side, and the owner's marks on nodes with `mark`, drafted
// on the device and sent as a message's `page_marks`.

/// One of a `segmented` node's options, read by the kit: this page's
/// (`selected`, nothing to follow), or another view to open.
public struct UiSegment: Equatable, Sendable, Identifiable {
    /// Its index in the node's options, the `item` an action names.
    public var item: Int
    public var label: String
    /// The label where room is short, such as a phone.
    public var short: String?
    public var count: Int?
    public var selected: Bool
    public var on: UiOn?
    var wideTitle: String
    var narrowTitle: String

    public var id: Int { item }

    /// What it reads as: the short label when narrow, and its count.
    public func title(narrow: Bool) -> String { narrow ? narrowTitle : wideTitle }

    /// A node's options this app can draw, read by the kit.
    public static func options(_ node: JSON) -> [UiSegment] {
        ((try? JSON.parse(uiSegments(node: node.serialized())))?.array ?? []).compactMap(UiSegment.init(kit:))
    }

    init?(kit json: JSON) {
        guard let label = json["label"].string else { return nil }
        item = json["item"].int ?? 0
        self.label = label
        short = json["short"].string
        count = json["count"].int
        selected = json["selected"] == true
        on = UiOn(kit: json["on"])
        wideTitle = json["title"].string ?? label
        narrowTitle = json["narrow_title"].string ?? label
    }
}

/// One of a `picker`'s options, read by the kit: its label and spans; the
/// selected one, or one opening another page.
public struct UiPickOption: Equatable, Sendable, Identifiable {
    public var item: Int
    public var label: String
    public var spans: [JSON]
    public var selected: Bool
    public var on: UiOn?

    public var id: Int { item }

    /// A node's options this app can draw, read by the kit.
    public static func options(_ node: JSON) -> [UiPickOption] {
        ((try? JSON.parse(uiPickOptions(node: node.serialized())))?.array ?? []).compactMap(UiPickOption.init(kit:))
    }

    init?(kit json: JSON) {
        guard let label = json["label"].string else { return nil }
        item = json["item"].int ?? 0
        self.label = label
        spans = json["spans"].array ?? []
        selected = json["selected"] == true
        on = UiOn(kit: json["on"])
    }
}

// MARK: Hunks

/// A line of a `diff_hunk`: its index in the node's `lines`, its op, its text, and its numbers on each side.
public struct HunkLine: Equatable, Hashable, Sendable {
    public enum Op: String, Sendable {
        case context = " "
        case added = "+"
        case removed = "-"
    }

    public var index: Int
    public var op: Op
    public var text: String
    public var old: Int?
    public var new: Int?

    public init(index: Int, op: Op, text: String, old: Int? = nil, new: Int? = nil) {
        self.index = index
        self.op = op
        self.text = text
        self.old = old
        self.new = new
    }
}

/// One row of a hunk side by side: the old line on the left, the new on the right.
public struct SplitRow: Equatable, Sendable {
    public var left: HunkLine?
    public var right: HunkLine?

    public init(left: HunkLine? = nil, right: HunkLine? = nil) {
        self.left = left
        self.right = right
    }
}

/// A hunk as it draws, read by the kit: its lines numbered, and side by side.
public struct HunkRead: Equatable, Sendable {
    public var lines: [HunkLine]
    public var split: [SplitRow]

    public init(lines: [HunkLine], split: [SplitRow]) {
        self.lines = lines
        self.split = split
    }
}

public enum DiffHunk {
    /// A file's `diff_hunk` nodes in order, in one call: each numbered from its
    /// own starts, or on from the one before (a part that continues it).
    public static func read(_ nodes: [JSON]) -> [HunkRead] {
        let sent = JSON.array(nodes.map { ["old_start": $0["old_start"], "new_start": $0["new_start"], "lines": $0["lines"]] })
        return ((try? JSON.parse(uiHunks(nodes: sent.serialized())))?.array ?? []).map { hunk in
            let lines = (hunk["lines"].array ?? []).compactMap { line -> HunkLine? in
                guard let op = line["op"].string.flatMap(HunkLine.Op.init(rawValue:)) else { return nil }
                return HunkLine(index: line["index"].int ?? 0, op: op, text: line["text"].string ?? "", old: line["old"].int, new: line["new"].int)
            }
            let at = { (i: JSON) in i.int.flatMap { $0 < lines.count ? lines[$0] : nil } }
            return HunkRead(lines: lines, split: (hunk["split"].array ?? []).map { SplitRow(left: at($0[0]), right: at($0[1])) })
        }
    }
}

// MARK: File trees

/// A file a `file_tree` lists.
public struct TreeFile: Equatable, Hashable, Sendable {
    public var path: String
    public var status: String
    public var add: Int
    public var del: Int
    /// The `diff_file` a tap scrolls to.
    public var node: String?

    public init(path: String, status: String = "modified", add: Int = 0, del: Int = 0, node: String? = nil) {
        self.path = path
        self.status = status
        self.add = add
        self.del = del
        self.node = node
    }
}

/// A `file_tree` drawn as rows: folders folded to their common path, then their files, each at its depth.
public struct FileTreeRow: Equatable, Hashable, Sendable, Identifiable {
    public var key: String
    public var name: String
    public var depth: Int
    /// A file's row; nil for a folder's.
    public var file: TreeFile?

    public var id: String { key }
}

public enum FileTree {
    /// A `file_tree`'s entries, with those of the `file_tree` nodes its `parts`
    /// name after them, in order: one list, as big changes send it in parts.
    public static func entries(_ page: UiPage, _ node: JSON) -> [JSON] {
        var entries = node["entries"].array ?? []
        var seen: Set<String> = []
        for key in (node["parts"].array ?? []).compactMap(\.string) where seen.insert(key).inserted {
            guard let part = page.nodes[key], part["kind"] == "file_tree" else { continue }
            entries += part["entries"].array ?? []
        }
        return entries
    }

    /// A tree's rows, read by the kit: folders folded to their common path and
    /// sorted, then their files in order, each at its depth.
    public static func rows(_ entries: [JSON]) -> [FileTreeRow] {
        guard let read = try? JSON.parse(uiFileTree(entries: JSON.array(entries).serialized())) else { return [] }
        let files = (read["files"].array ?? []).map { f in
            TreeFile(path: f["path"].string ?? "", status: f["status"].string ?? "modified", add: f["add"].int ?? 0, del: f["del"].int ?? 0, node: f["node"].string)
        }
        return (read["rows"].array ?? []).map { row in
            FileTreeRow(
                key: row["key"].string ?? "", name: row["name"].string ?? "", depth: row["depth"].int ?? 0,
                file: row["file"].int.flatMap { $0 < files.count ? files[$0] : nil })
        }
    }
}

// MARK: Marks on page nodes

/// What a node with `mark` says of itself: the item the plugin names it by, and a label per line.
public struct UiMark: Equatable, Sendable {
    public var item: String
    public var labels: [String]

    public init(item: String, labels: [String] = []) {
        self.item = item
        self.labels = labels
    }

    public init?(_ node: JSON?) {
        guard let node, let item = node["mark"]["item"].string else { return nil }
        self.init(item: item, labels: (node["mark"]["labels"].array ?? []).compactMap(\.string))
    }

    var json: JSON { ["mark": ["item": .string(item), "labels": .array(labels.map(JSON.string))]] }

    /// A line's label: its own, else its place (`line N`).
    public func label(_ line: Int) -> String { place(line: line, endLine: nil) ?? "line \(line + 1)" }

    /// Where a mark is, in its node's labels: `new 42`, `new 42 to new 44`; nil for the node itself.
    public func place(line: Int?, endLine: Int?) -> String? {
        uiMarkWhere(node: json.serialized(), line: line.map { UInt32($0) }, endLine: endLine.map { UInt32($0) })
    }

    /// A draft's place in words: its file's path (else this item), then its lines, else "Whole file".
    public func words(key: String, path: String?, line: Int?, endLine: Int?) -> String {
        uiMarkPlace(
            node: json.serialized(), key: key, file: path.map { JSON.object(["path": .string($0)]) }?.serialized() ?? "null",
            line: line.map { UInt32($0) }, endLine: endLine.map { UInt32($0) })
    }
}

/// A page mark as the owner drafts it on this device: a node, a line or range of its lines, and a note.
public struct PageMarkDraft: Codable, Equatable, Hashable, Sendable, Identifiable {
    public var id: String
    public var node: String
    public var line: Int?
    public var endLine: Int?
    public var note: String

    public init(id: String = UUID().uuidString, node: String, line: Int? = nil, endLine: Int? = nil, note: String = "") {
        self.id = id
        self.node = node
        self.line = line
        self.endLine = line == nil ? nil : endLine
        self.note = note
    }

    /// Whether a line of its node is inside it.
    public func covers(_ index: Int) -> Bool {
        guard let line else { return false }
        return index >= line && index <= (endLine ?? line)
    }

    /// Its last line, where its note goes under.
    public var lastLine: Int? { line.map { endLine ?? $0 } }
}

/// A place being marked: a node, and a line or range of its lines; `id` is the draft's when one is edited.
public struct MarkPlace: Equatable, Sendable {
    public var node: String
    public var line: Int?
    public var endLine: Int?
    public var id: String?

    public init(node: String, line: Int? = nil, endLine: Int? = nil, id: String? = nil) {
        self.node = node
        self.line = line
        self.endLine = endLine
        self.id = id
    }

    public func covers(_ index: Int) -> Bool {
        guard let line else { return false }
        return index >= line && index <= (endLine ?? line)
    }

    public var lastLine: Int? { line.map { endLine ?? $0 } }
}

public enum PageMarks {
    public static let most = 20
    public static let noteMost = 1000

    /// What a gesture on a line does to the place being marked, shared with the web.
    public enum Gesture: String, Sendable { case tap, press, extend, drag }
    public enum Picked: Equatable, Sendable {
        case place(MarkPlace)
        case edit(String)
        case clear
    }

    /// A gesture on `line` of `node`, with the place being marked and the
    /// drafts held: a tap makes a range from the line picked before in the
    /// same node, the same line again picks nothing, and a draft's first line
    /// edits it; a range reaches at most 50 lines past its first.
    public static func pick(_ editing: MarkPlace?, _ drafts: [PageMarkDraft], node: String, line: Int, gesture: Gesture, from: Int? = nil) -> Picked {
        let place = editing.map { p -> JSON in
            var f: [String: JSON] = ["node": .string(p.node)]
            if let line = p.line { f["line"] = .number(Double(line)) }
            if let end = p.endLine { f["end_line"] = .number(Double(end)) }
            if let id = p.id { f["id"] = .string(id) }
            return .object(f)
        } ?? .null
        let held = JSON.array(drafts.map { d in d.line.map { ["id": .string(d.id), "node": .string(d.node), "line": .number(Double($0))] } ?? ["id": .string(d.id), "node": .string(d.node)] })
        let got = (try? JSON.parse(
            uiMarkPick(editing: place.serialized(), drafts: held.serialized(), node: node, line: UInt32(line), gesture: gesture.rawValue, from: from.map { UInt32($0) }))) ?? .null
        if let id = got["edit"].string { return .edit(id) }
        let p = got["place"]
        guard let at = p["node"].string else { return .clear }
        return .place(MarkPlace(node: at, line: p["line"].int, endLine: p["end_line"].int))
    }

    /// A note as a mark keeps it: trimmed, at most 1,000 characters; nil when blank.
    public static func note(_ text: String) -> String? { uiMarkNote(text: text) }

    /// Why these drafts can't go yet, else nil: the server's limits.
    public static func problem(_ drafts: [PageMarkDraft]) -> String? {
        uiMarksProblem(drafts: JSON.array(drafts.map { ["node": .string($0.node), "note": .string($0.note)] }).serialized())
    }

    /// The `page_marks` of a send, numbered 1 to N in the order drafted.
    public static func wire(plugin: String, page: String, _ drafts: [PageMarkDraft]) -> [WirePageMark] {
        drafts.enumerated().map { i, d in
            WirePageMark(
                number: UInt32(i + 1), plugin: plugin, page: page, node: d.node, line: d.line.map { UInt32($0) },
                end_line: d.line != nil && d.endLine != nil && d.endLine != d.line ? d.endLine.map { UInt32($0) } : nil,
                note: d.note.trimmingCharacters(in: .whitespacesAndNewlines))
        }
    }

    /// Each mark as the owner's message shows it: its node's item and its lines' labels.
    public static func shown(_ page: UiPage, _ marks: [WirePageMark]) -> [WirePageMarkShown] {
        marks.map { m in
            let mark = UiMark(page.nodes[m.node])
            return WirePageMarkShown(
                number: m.number, plugin: m.plugin, page: m.page, item: mark?.item ?? m.node,
                where: mark?.place(line: m.line.map(Int.init), endLine: m.end_line.map(Int.init)), note: m.note)
        }
    }

    /// The `page_marks` field of a `send` frame.
    public static func json(_ marks: [WirePageMark]) -> JSON {
        .array(
            marks.map { m in
                var fields: [String: JSON] = [
                    "number": .number(Double(m.number)), "plugin": .string(m.plugin), "page": .string(m.page),
                    "node": .string(m.node), "note": .string(m.note),
                ]
                if let line = m.line { fields["line"] = .number(Double(line)) }
                if let end = m.end_line { fields["end_line"] = .number(Double(end)) }
                return .object(fields)
            })
    }

    /// Drafts as this device kept them; anything it cannot read is dropped.
    public static func kept(_ data: Data?) -> [PageMarkDraft] {
        guard let data, let value = try? JSON.parse(String(decoding: data, as: UTF8.self)) else { return [] }
        return (value.array ?? []).compactMap { d in
            guard let id = d["id"].string, let node = d["node"].string else { return nil }
            let line = d["line"].number.flatMap { $0 >= 0 ? Int($0) : nil }
            let end = line == nil ? nil : d["endLine"].number.flatMap { $0 >= 0 ? Int($0) : nil }
            return PageMarkDraft(id: id, node: node, line: line, endLine: end, note: d["note"].string ?? "")
        }
    }

    /// Where a page's drafts are kept on this device.
    public static func key(plugin: String, page: String) -> String { "ui-marks:\(plugin):\(page)" }

    /// The chat a page's marks go to: its root node's `chat`.
    public static func chat(_ page: UiPage) -> String? {
        guard let chat = page.nodes[page.root]?["chat"].string, !chat.isEmpty else { return nil }
        return chat
    }

    /// Whether a page takes marks: it names its chat and has a node with `mark`.
    public static func takes(_ page: UiPage) -> Bool {
        chat(page) != nil && page.nodes.values.contains { !$0["mark"]["item"].isNull }
    }

    /// The plugin page a `vendetta://page/PLUGIN/PAGE` link names.
    public static func link(_ url: URL) -> (plugin: String, page: String)? {
        let read = (try? JSON.parse(uiPageLink(href: url.absoluteString))) ?? .null
        guard let plugin = read["plugin"].string, let page = read["page"].string else { return nil }
        return (plugin, page)
    }
}

extension UiPage {
    /// The `diff_file` a node is in: itself, or the one whose children name it.
    public func file(of key: String) -> String? {
        if nodes[key]?["kind"] == "diff_file" { return key }
        return nodes.first { $0.value["kind"] == "diff_file" && ($0.value["children"].array ?? []).contains(.string(key)) }?.key
    }
}
