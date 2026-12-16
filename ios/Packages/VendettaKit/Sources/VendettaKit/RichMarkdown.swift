import Foundation

/// Inline styles a composer applies while the owner writes.
public struct RichStyle: OptionSet, Hashable, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }

    public static let bold = RichStyle(rawValue: 1)
    public static let italic = RichStyle(rawValue: 2)
    public static let strike = RichStyle(rawValue: 4)
    public static let code = RichStyle(rawValue: 8)
}

/// A stretch of a paragraph in one style, a link's when `link` is set.
public struct RichRun: Equatable, Sendable {
    public var text: String
    public var style: RichStyle
    public var link: String?

    public init(_ text: String, _ style: RichStyle = [], link: String? = nil) {
        self.text = text
        self.style = style
        self.link = link
    }
}

/// What a whole line is: plain, a quote, a bulleted item, or a line of a code block.
public enum RichBlock: String, Sendable {
    case plain, quote, bullet, code
}

/// One line of a composer's text.
public struct RichParagraph: Equatable, Sendable {
    public var block: RichBlock
    public var runs: [RichRun]
    /// The first line of a code block keeps its fence's language.
    public var fence: String?

    public init(_ block: RichBlock = .plain, _ runs: [RichRun], fence: String? = nil) {
        self.block = block
        self.runs = runs
        self.fence = fence
    }

    public var text: String { runs.map(\.text).joined() }
}

/// The Markdown a composer sends, read into styled lines and written back,
/// as the kit does it for both apps (`crates/kit/src/rich_text.rs`).
/// Anything it does not read stays as typed, so the text round-trips:
/// `markdown(parse(text)) == text` for the Markdown it writes and for plain text.
public enum RichMarkdown {
    public static func parse(_ markdown: String) -> [RichParagraph] {
        richParse(markdown: markdown).map { p in
            RichParagraph(RichBlock(rawValue: p.block) ?? .plain, p.runs.map(run), fence: p.fence)
        }
    }

    /// One line's inline Markdown: code spans, links, bold, italic, and strikethrough.
    public static func inline(_ text: String) -> [RichRun] {
        richInline(text: text).map(run)
    }

    public static func markdown(_ paragraphs: [RichParagraph]) -> String {
        richWrite(paragraphs: paragraphs.map { KitRichParagraph(block: $0.block.rawValue, runs: $0.runs.map(kit), fence: $0.fence) })
    }

    /// One line's runs as inline Markdown.
    public static func inlineMarkdown(_ runs: [RichRun]) -> String {
        richInlineMarkdown(runs: runs.map(kit))
    }

    /// Neighbouring runs in the same style and link become one.
    public static func merge(_ runs: [RichRun]) -> [RichRun] {
        richMerge(runs: runs.map(kit)).map(run)
    }

    private static func run(_ run: KitRichRun) -> RichRun {
        RichRun(run.text, RichStyle(rawValue: Int(run.style)), link: run.link)
    }

    private static func kit(_ run: RichRun) -> KitRichRun {
        KitRichRun(text: run.text, style: UInt8(truncatingIfNeeded: run.style.rawValue), link: run.link)
    }
}
