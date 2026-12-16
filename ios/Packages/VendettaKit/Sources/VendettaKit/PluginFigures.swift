import Foundation

// Plugin UI's figures (docs/dev/plugin-ui.md, Elements): a `nav` entry's
// `status`, and the `meter`, `sparkline`, and `table` elements as the kit
// reads them (`UiPage.read`), so the views only draw.

/// A `nav` entry's status: a short figure in a tone, drawn where its count goes.
public struct UiStatus: Equatable, Hashable, Sendable {
    public var text: String
    public var tone: String?
    /// A dot of its tone goes before it: it asks for the owner, or is past that.
    public var dot: Bool

    public init(text: String, tone: String? = nil) {
        self.text = text
        self.tone = tone
        dot = tone == "ask" || tone == "alarm"
    }

    /// A contribution's `status`, read by the kit: trimmed, at most 12 characters; nil without text.
    public init?(_ json: JSON) {
        self.init(kit: (try? JSON.parse(uiStatus(statusValue: json.serialized()))) ?? .null)
    }

    init?(kit json: JSON) {
        guard let text = json["text"].string else { return nil }
        self.text = text
        tone = json["tone"].string
        dot = json["dot"] == true
    }
}

/// A `meter`: a title, its figure at the end of the line, a thin bar filled to
/// `value`, and a quieter caption; `compact` is a section's title-line gauge.
public struct UiMeter: Equatable, Sendable {
    public var title: String
    /// From 0 to 1.
    public var value: Double
    public var text: String?
    public var caption: String?
    public var tone: String?
    public var compact: Bool
    /// What it says to a screen reader: its title and its figure, else the percent.
    public var spoken: String

    /// A node's meter, read by the kit.
    public init(_ node: JSON) { self.init(kit: (try? JSON.parse(uiMeter(node: node.serialized()))) ?? .null) }

    init(kit json: JSON) {
        title = json["title"].string ?? ""
        value = json["value"].number ?? 0
        text = json["text"].string
        caption = json["caption"].string
        tone = json["tone"].string
        compact = json["compact"] == true
        spoken = json["spoken"].string ?? ""
    }
}

/// A `sparkline`: a calm line (or `bars`, one per point) of at most 240
/// points, oldest first, scaled to `max` or the largest point; a `null` is a gap.
public struct UiSparkline: Equatable, Sendable {
    public var title: String?
    /// Its points as given, oldest first, nil a gap.
    public var points: [Double?]
    /// What the top of the box stands for.
    public var scale: Double
    /// Each point's height from 0 to 1, nil for a gap.
    public var heights: [Double?]
    /// The line's unbroken runs, each its points' places.
    public var runIndexes: [[Int]]
    public var bars: Bool
    public var text: String?
    public var caption: String?
    public var tone: String?

    /// A node's sparkline, read by the kit.
    public init(_ node: JSON) { self.init(kit: (try? JSON.parse(uiSparkline(node: node.serialized()))) ?? .null) }

    init(kit json: JSON) {
        title = json["title"].string
        points = (json["points"].array ?? []).map(\.number)
        scale = json["scale"].number ?? 1
        heights = (json["heights"].array ?? []).map(\.number)
        runIndexes = (json["runs"].array ?? []).map { ($0.array ?? []).compactMap(\.int) }
        bars = json["bars"] == true
        text = json["text"].string
        caption = json["caption"].string
        tone = json["tone"].string
    }

    /// The line's unbroken runs: each point's place in the whole and its height.
    public var runs: [[(index: Int, height: Double)]] {
        runIndexes.map { run in run.map { (index: $0, height: heights[$0] ?? 0) } }
    }
}

/// A `table` as drawn at a width: a ruled grid of at most 8 columns and 64
/// rows. `end` columns are figures; a phone's leaves out `narrow: false`
/// ones; a `muted` row is dimmed.
public struct UiTable: Equatable, Sendable {
    public struct Column: Equatable, Sendable {
        public var label: String
        /// `align: end`: figures, end-aligned in mono.
        public var end: Bool
    }

    /// A cell: a string, or a span with its tone, mono, and faint.
    public struct Cell: Equatable, Sendable {
        public var text: String
        public var tone: String?
        public var mono: Bool
        public var faint: Bool
    }

    public struct Row: Equatable, Sendable {
        public var cells: [Cell]
        public var muted: Bool
    }

    public var title: String?
    public var columns: [Column]
    public var rows: [Row]
    public var empty: String?

    /// A node's table, read by the kit, as drawn wide or on a phone.
    public init(_ node: JSON, narrow: Bool = false) {
        self.init(kit: (try? JSON.parse(uiTable(node: node.serialized(), narrow: narrow))) ?? .null)
    }

    init(kit json: JSON) {
        title = json["title"].string
        columns = (json["columns"].array ?? []).map { Column(label: $0["label"].string ?? "", end: $0["end"] == true) }
        rows = (json["rows"].array ?? []).map { row in
            Row(
                cells: (row["cells"].array ?? []).map {
                    Cell(text: $0["text"].string ?? "", tone: $0["tone"].string, mono: $0["mono"] == true, faint: $0["faint"] == true)
                }, muted: row["muted"] == true)
        }
        empty = json["empty"].string
    }
}
