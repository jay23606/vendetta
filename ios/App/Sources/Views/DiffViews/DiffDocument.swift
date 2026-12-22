import SwiftUI
import VendettaKit

// Plugin page elements for code changes (docs/dev/plugin-ui-diffs.md):
// the document's state — files opened or closed here, the place being marked
// and its note, lazy files' loads, and each hunk's lines read once per
// revision of the page.

/// What the document keeps while it shows: files opened or closed here, the
/// place being marked and its note, lazy files' loads, and each hunk's lines
/// read once per revision of the page.
@MainActor
@Observable
final class DiffDocument {
    enum Load: Equatable { case loading, failed }

    let plugin: String
    let pageID: String
    /// A new revision reads the place being marked again, as its lines' labels may have moved.
    var page: UiPage {
        didSet { if page.rev != oldValue.rev { fresh() } }
    }
    var toggled: [String: Bool] = [:]
    var editing: MarkPlace? {
        // Its lines in words, read by the kit when the place changes, never while drawing.
        didSet {
            guard editing != oldValue else { return }
            readEditingWhere()
        }
    }
    /// Where the place being marked is: `new 42 to new 44`; nil for a whole node.
    private(set) var editingWhere: String?
    var note = ""
    var loads: [String: Load] = [:]

    @ObservationIgnored private var cacheRev: UInt64?
    @ObservationIgnored private var readCache: [String: HunkRead] = [:]
    @ObservationIgnored private var widthCache: [String: CGFloat] = [:]
    @ObservationIgnored private var treeCache: [String: [TreeFile]] = [:]
    @ObservationIgnored private var threadCache: [String: [Int: [String]]] = [:]
    @ObservationIgnored private var problemCache: (drafts: [PageMarkDraft], problem: String?)?
    @ObservationIgnored private var placeCache: [PageMarkDraft: String] = [:]

    init(plugin: String, pageID: String, page: UiPage) {
        self.plugin = plugin
        self.pageID = pageID
        self.page = page
    }

    func node(_ key: String) -> JSON { page.nodes[key] ?? .null }

    private func fresh() {
        guard cacheRev != page.rev else { return }
        cacheRev = page.rev
        readCache = [:]
        widthCache = [:]
        treeCache = [:]
        placeCache = [:]
        threadCache = [:]
        if editing != nil { readEditingWhere() }
    }

    private func readEditingWhere() {
        editingWhere = editing.flatMap { place in UiMark(page.nodes[place.node])?.place(line: place.line, endLine: place.endLine) }
    }

    // MARK: Files

    func isOpen(_ key: String) -> Bool { toggled[key] ?? (node(key)["collapsed"] != true) }

    func toggle(_ key: String) {
        Haptics.select()
        toggled[key] = !isOpen(key)
    }

    /// A file's hunks and threads, as they draw: hunks in order, a part without
    /// starts numbered on from the one before.
    func hunks(of file: String) -> [String] {
        page.keys(node(file)).filter { node($0)["kind"] == "diff_hunk" }
    }

    /// A hunk's lines and its rows side by side, read by the kit once per
    /// revision with the file's other hunks, so a part that continues a hunk
    /// goes on from it.
    func read(_ hunk: String) -> HunkRead {
        fresh()
        if let held = readCache[hunk] { return held }
        let keys = page.file(of: hunk).map { hunks(of: $0) } ?? [hunk]
        for (key, read) in zip(keys, DiffHunk.read(keys.map(node))) { readCache[key] = read }
        if readCache[hunk] == nil { readCache[hunk] = DiffHunk.read([node(hunk)]).first }
        return readCache[hunk] ?? HunkRead(lines: [], split: [])
    }

    func lines(_ hunk: String) -> [HunkLine] { read(hunk).lines }

    /// How wide a hunk's longest line is drawn on one line at the standard text size, measured once per revision.
    func width(_ hunk: String) -> CGFloat {
        fresh()
        if let held = widthCache[hunk] { return held }
        let width = lines(hunk).reduce(0) { max($0, Code.width($1.text)) }
        widthCache[hunk] = width
        return width
    }

    /// A file tree's files, its parts' after its own, read once per revision.
    func treeFiles(_ key: String) -> [TreeFile] {
        fresh()
        if let held = treeCache[key] { return held }
        let files = FileTree.files(FileTree.entries(page, node(key)))
        treeCache[key] = files
        return files
    }

    /// A hunk's threads by the line they sit under.
    func threads(_ hunk: String) -> [Int: [String]] {
        fresh()
        if let held = threadCache[hunk] { return held }
        var at: [Int: [String]] = [:]
        if let file = page.file(of: hunk) {
            for key in page.keys(node(file)) where node(key)["kind"] == "thread" {
                let anchor = node(key)["anchor"]
                if anchor["node"].string == hunk, let line = anchor["line"].int { at[line, default: []].append(key) }
            }
        }
        threadCache[hunk] = at
        return at
    }

    /// A file's threads drawn under its header: on the file, or on a line not shown.
    func looseThreads(_ file: String) -> [String] {
        let hunks = Set(hunks(of: file))
        return page.keys(node(file)).filter { key in
            let thread = node(key)
            guard thread["kind"] == "thread" else { return false }
            guard let anchor = thread["anchor"]["node"].string, hunks.contains(anchor), thread["anchor"]["line"].int != nil
            else { return true }
            return false
        }
    }

    /// A lazy file without its hunks yet.
    func waiting(_ file: String) -> Bool { node(file)["lazy"] == true && hunks(of: file).isEmpty }

    /// Asks the plugin for a lazy file's hunks, through its first action; they come by patch.
    func load(_ file: String, model: AppModel) {
        guard waiting(file), loads[file] == nil, page.read(file).actions.contains(where: { $0.item == 0 }) else { return }
        loads[file] = .loading
        Task {
            let ok = await model.uiAction(plugin, node: file, page: pageID, item: 0)
            if !ok { loads[file] = .failed }
        }
    }

    // MARK: Marks

    func drafts(_ model: AppModel) -> [PageMarkDraft] { model.pageMarks(plugin, pageID).marks }

    private func setDrafts(_ model: AppModel, _ marks: [PageMarkDraft]) {
        var held = model.pageMarks(plugin, pageID)
        held.marks = marks
        model.setPageMarks(plugin, pageID, held)
    }

    /// A tap on a line's number: a new place, the range from the line picked
    /// before in the same node, or the draft that starts there.
    func pick(_ hunk: String, _ line: Int, model: AppModel) {
        Haptics.select()
        let starting = editing?.id != nil || editing?.node != hunk || editing?.line == nil
        switch PageMarks.pick(editing, drafts(model), node: hunk, line: line, gesture: .tap) {
        case .clear: editing = nil
        case .edit(let id): edit(id, model: model)
        case .place(let place):
            if starting { note = "" }
            editing = place
        }
    }

    func markNode(_ key: String) {
        Haptics.select()
        note = ""
        editing = MarkPlace(node: key)
    }

    func edit(_ id: String, model: AppModel) {
        guard let draft = drafts(model).first(where: { $0.id == id }) else { return }
        note = draft.note
        editing = MarkPlace(node: draft.node, line: draft.line, endLine: draft.endLine, id: id)
    }

    func save(model: AppModel) {
        guard let editing else { return }
        guard let text = PageMarks.note(note) else { return }
        var marks = drafts(model)
        if let id = editing.id, let at = marks.firstIndex(where: { $0.id == id }) {
            marks[at].note = text
        } else {
            marks.append(PageMarkDraft(node: editing.node, line: editing.line, endLine: editing.endLine, note: text))
        }
        setDrafts(model, marks)
        Haptics.select()
        self.editing = nil
        note = ""
    }

    func cancel() {
        editing = nil
        note = ""
    }

    func remove(_ id: String, model: AppModel) {
        setDrafts(model, drafts(model).filter { $0.id != id })
        if editing?.id == id { cancel() }
    }

    /// Drafts whose node left the page can't be sent: they go, with a word.
    func dropGone(model: AppModel) {
        let marks = drafts(model)
        let kept = marks.filter { UiMark(page.nodes[$0.node]) != nil }
        guard kept.count != marks.count else { return }
        setDrafts(model, kept)
        model.toast = AppModel.Toast(text: marks.count - kept.count == 1 ? "A mark's place left the page." : "Some marks' places left the page.")
    }

    /// Why the drafts can't go yet, else nil: read by the kit when they change.
    func problem(_ drafts: [PageMarkDraft]) -> String? {
        if let held = problemCache, held.drafts == drafts { return held.problem }
        let problem = PageMarks.problem(drafts)
        problemCache = (drafts, problem)
        return problem
    }

    /// A draft's place in words, its file and lines: read by the kit once a draft and revision.
    func place(_ draft: PageMarkDraft) -> String {
        fresh()
        if let held = placeCache[draft] { return held }
        let words = readPlace(draft)
        placeCache[draft] = words
        return words
    }

    private func readPlace(_ draft: PageMarkDraft) -> String {
        let path = page.file(of: draft.node).flatMap { node($0)["path"].string }
        guard let mark = UiMark(page.nodes[draft.node]) else { return "\(path ?? draft.node) · Whole file" }
        return mark.words(key: draft.node, path: path, line: draft.line, endLine: draft.endLine)
    }
}
