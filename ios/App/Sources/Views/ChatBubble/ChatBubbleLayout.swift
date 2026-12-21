import SwiftUI
import UIKit
import VendettaKit

extension ChatBubble {
    // MARK: Layout

    /// Where a row's pieces go in a cell of a width, and how tall it is: the same
    /// whether it is measured off screen or drawn.
    @MainActor
    struct Layout {
        var height: CGFloat = 0
        var day: CGRect?
        var quote: CGRect?
        var quoteRule: CGRect?
        /// The owner's surface or a card's.
        var surface: CGRect?
        /// A working line's rule, and its width.
        var rule: CGRect?
        var label: CGRect?
        /// The content, its parts placed within it; clipped to its frame and faded at its foot when `clamped`.
        var body: CGRect = .zero
        var clamped = false
        var parts: [Placed] = []
        var more: CGRect?
        var footer: CGRect?
        /// The widths text was laid out at where its frame is as wide as its glyphs: drawing lays it out the same.
        var columnWidth: CGFloat = 0
        var quoteWidth: CGFloat = 0
        var footerWidth: CGFloat = 0

        struct Placed {
            var frame: CGRect
            /// A quote's bar, a tool run's rule, a code block's or table's header.
            var bar: CGRect?
            /// A list's markers, a table's cells' frames, changes' marks.
            var markers: [CGRect] = []
            var items: [CGRect] = []
            /// A code block's or table's content, as wide as it is (it scrolls sideways).
            var inner: CGSize = .zero
            /// A plan's phase names, the rules joining its items, and their reply buttons.
            var names: [CGRect] = []
            var joins: [CGRect] = []
            var taps: [CGRect] = []
            /// A plan's items' links, in order.
            var links: [CGRect] = []
        }

        init(_ row: Row, _ content: Content, width: CGFloat) {
            let scale = UIScreen.main.scale
            func px(_ value: CGFloat) -> CGFloat { (value * scale).rounded(.up) / scale }
            let room = max(width - 24, 1)
            var y: CGFloat = 0
            if let date = row.day {
                let h = px(TextMeasure.size(dayText(date), width: room).height)
                day = CGRect(x: 12, y: y + 16, width: room, height: h)
                y += 16 + h + 6 + 2
            }
            if row.first { y += 8 }
            // How wide its text may be, and where its column sits.
            let card = row.origin != nil
            let textWidth: CGFloat
            if row.owner {
                textWidth = room - 48 - 24
            } else if card {
                textWidth = room - 26
            } else if row.ruled {
                textWidth = min(room, 680) - 12
            } else {
                textWidth = min(room, 680) - 4
            }
            // The quote it replies to, above it, at its column's edge.
            if let text = content.quote {
                // `ReplyQuote`: a rule and two lines, padded by 2, at its column's edge.
                let column = row.owner ? room - 48 : room
                quoteWidth = column - 11
                let size = TextMeasure.size(text, width: quoteWidth, lines: 2)
                let w = size.width + 11
                let h = px(size.height)
                let x = row.owner ? 12 + room - w : 12
                quoteRule = CGRect(x: x + 2, y: y + 2, width: 1, height: h)
                quote = CGRect(x: x + 9, y: y + 2, width: size.width, height: h)
                y += h + 4 + 4
            }
            // The content, top to bottom, from 0 at its own left.
            var placed: [Placed] = []
            var top: CGFloat = 0
            var used: CGFloat = 0
            for (index, part) in content.parts.enumerated() {
                if index > 0 {
                    if case .kicker = content.parts[index - 1] {
                        switch part {
                        case .changes, .lines: top += 4
                        default: top += 10
                        }
                    } else {
                        top += 8
                    }
                }
                switch part {
                case .kicker(let text), .text(let text, _):
                    var extra: CGFloat = 0
                    if case .text(_, let pad) = part { extra = pad }
                    let size = TextMeasure.size(text, width: textWidth)
                    placed.append(Placed(frame: CGRect(x: 0, y: top + extra, width: textWidth, height: px(size.height))))
                    top += extra + px(size.height)
                    used = max(used, size.width)
                case .lines(let text, let lines):
                    let size = TextMeasure.size(text, width: textWidth, lines: lines)
                    placed.append(Placed(frame: CGRect(x: 0, y: top, width: textWidth, height: px(size.height))))
                    top += px(size.height)
                    used = max(used, size.width)
                case .quote(let text):
                    let size = TextMeasure.size(text, width: textWidth - 11)
                    let h = px(size.height)
                    placed.append(Placed(frame: CGRect(x: 11, y: top, width: textWidth - 11, height: h), bar: CGRect(x: 0, y: top, width: 3, height: h)))
                    top += h
                    used = max(used, size.width + 11)
                case .list(let items):
                    var entry = Placed(frame: .zero)
                    let start = top
                    for (n, item) in items.enumerated() {
                        if n > 0 { top += 4 }
                        let mark = TextMeasure.size(item.marker, width: textWidth)
                        let left = item.indent + mark.width + 6
                        let size = TextMeasure.size(item.text, width: max(textWidth - left, 1))
                        let h = px(max(size.height, mark.height))
                        entry.markers.append(CGRect(x: item.indent, y: top, width: mark.width, height: px(mark.height)))
                        entry.items.append(CGRect(x: left, y: top, width: max(textWidth - left, 1), height: px(size.height)))
                        used = max(used, left + size.width)
                        top += h
                    }
                    entry.frame = CGRect(x: 0, y: start, width: textWidth, height: top - start)
                    placed.append(entry)
                case .changes(let lines):
                    var entry = Placed(frame: .zero)
                    let start = top
                    for (n, line) in lines.enumerated() {
                        if n > 0 { top += 4 }
                        let size = TextMeasure.size(line.text, width: max(textWidth - 22, 1))
                        let h = px(size.height)
                        entry.markers.append(CGRect(x: 0, y: top, width: 14, height: h))
                        entry.items.append(CGRect(x: 22, y: top, width: max(textWidth - 22, 1), height: h))
                        used = max(used, 22 + size.width)
                        top += h
                    }
                    entry.frame = CGRect(x: 0, y: start, width: textWidth, height: top - start)
                    placed.append(entry)
                case .plan(let phases):
                    let marker = UIFontMetrics(forTextStyle: .subheadline).scaledValue(for: Quiet.Metrics.stepMarker)
                    var entry = Placed(frame: .zero)
                    let start = top
                    for (p, phase) in phases.enumerated() {
                        if p > 0 { top += 10 }
                        if let name = phase.name {
                            let h = px(TextMeasure.size(name, width: textWidth).height)
                            entry.names.append(CGRect(x: 0, y: top, width: textWidth, height: h))
                            top += h + 2 + 4
                        }
                        for (n, step) in phase.steps.enumerated() {
                            if n > 0 { top += 4 }
                            let width = max(textWidth - marker - 10 - (step.reply ? 42 : 0), 1)
                            let h = px(TextMeasure.size(step.text, width: width).height)
                            var column = h
                            if !step.links.isEmpty {
                                // One line of links under it, 12 apart, each at least 24 tall.
                                var x = marker + 10
                                let line = max(24, step.links.map { px(TextMeasure.size($0.title, width: width, lines: 1).height) }.max() ?? 0)
                                for link in step.links {
                                    let w = min(TextMeasure.size(link.title, width: width, lines: 1).width, marker + 10 + width - x)
                                    entry.links.append(CGRect(x: x, y: top + h + 2, width: max(w, 0), height: line))
                                    x += w + 12
                                }
                                column += 2 + line
                            }
                            let row = max(marker + 2, column + (step.last ? 0 : 8), step.reply ? 28 : 0)
                            entry.markers.append(CGRect(x: 0, y: top + 2, width: marker, height: marker))
                            entry.items.append(CGRect(x: marker + 10, y: top, width: width, height: h))
                            if step.reply { entry.taps.append(CGRect(x: textWidth - 32, y: top, width: 32, height: 28)) }
                            if !step.last {
                                entry.joins.append(CGRect(x: marker / 2 - 0.5, y: top + marker + 5, width: 1, height: max(row - marker - 6, 0)))
                            }
                            top += row
                        }
                    }
                    entry.frame = CGRect(x: 0, y: start, width: textWidth, height: top - start)
                    used = textWidth
                    placed.append(entry)
                case .tools(let lines):
                    var entry = Placed(frame: .zero)
                    let start = top
                    top += 3
                    for n in lines.indices {
                        if n > 0 { top += 2 }
                        // `ToolCallRun`'s line: as tall as its name's callout line, whatever its icon and detail.
                        let h = px(UIFont.preferredFont(forTextStyle: .callout).lineHeight)
                        entry.items.append(CGRect(x: 10, y: top, width: textWidth - 10, height: h))
                        top += h
                    }
                    top += 3
                    entry.frame = CGRect(x: 0, y: start, width: textWidth, height: top - start)
                    entry.bar = CGRect(x: 0, y: start, width: 1, height: top - start)
                    used = textWidth
                    placed.append(entry)
                case .code(let language, let code, _):
                    let header = px(TextMeasure.size(language, width: textWidth - 64, lines: 1).height) + 12
                    let body = TextMeasure.size(code, width: 100_000)
                    let h = header + px(body.height) + 20
                    var entry = Placed(frame: CGRect(x: 0, y: top, width: textWidth, height: h))
                    entry.bar = CGRect(x: 0, y: 0, width: textWidth, height: header)
                    entry.inner = CGSize(width: ceil(body.width) + 20, height: px(body.height) + 20)
                    placed.append(entry)
                    top += h
                    used = textWidth
                case .table(let rows):
                    let columns = rows.map(\.count).max() ?? 0
                    var widths = [CGFloat](repeating: 0, count: columns)
                    var heights: [CGFloat] = []
                    for cells in rows {
                        var h: CGFloat = 0
                        for (c, cell) in cells.enumerated() {
                            let size = TextMeasure.size(cell, width: 100_000)
                            widths[c] = max(widths[c], ceil(size.width))
                            h = max(h, px(size.height))
                        }
                        heights.append(h)
                    }
                    var entry = Placed(frame: .zero)
                    var cy: CGFloat = 10
                    for (r, cells) in rows.enumerated() {
                        if r > 0 { cy += 6 }
                        if r == 1 {
                            entry.markers.append(CGRect(x: 10, y: cy, width: widths.reduce(0, +) + CGFloat(max(columns - 1, 0)) * 12, height: 1 / scale))
                            cy += 1 / scale + 6
                        }
                        var cx: CGFloat = 10
                        for c in 0..<cells.count {
                            entry.items.append(CGRect(x: cx, y: cy, width: widths[c], height: heights[r]))
                            cx += widths[c] + 12
                        }
                        cy += heights[r]
                    }
                    cy += 10
                    entry.inner = CGSize(width: widths.reduce(0, +) + CGFloat(max(columns - 1, 0)) * 12 + 20, height: cy)
                    entry.frame = CGRect(x: 0, y: top, width: textWidth, height: cy)
                    placed.append(entry)
                    top += cy
                    used = textWidth
                case .rule:
                    placed.append(Placed(frame: CGRect(x: 0, y: top, width: textWidth, height: 1 / scale)))
                    top += 1 / scale
                case .more(let title, let expand):
                    let size = TextMeasure.size(moreTitle(title, expand: expand, dark: row.dark), width: textWidth)
                    placed.append(Placed(frame: CGRect(x: 0, y: top, width: size.width, height: px(size.height))))
                    top += px(size.height)
                    used = max(used, size.width)
                }
            }
            parts = placed
            columnWidth = textWidth
            var contentHeight = top
            if row.owner {
                let bubble = CGSize(width: min(ceil(used), textWidth) + 24, height: contentHeight + 18)
                let origin = CGPoint(x: 12 + room - bubble.width, y: y)
                surface = CGRect(origin: origin, size: bubble)
                body = CGRect(x: origin.x + 12, y: y + 9, width: bubble.width - 24, height: contentHeight)
                y += bubble.height
            } else if card, let text = content.label {
                // A card: its label, its text clamped until opened, and Show more or less.
                var cy = y + 10
                let size = TextMeasure.size(text, width: textWidth, lines: 1)
                label = CGRect(x: 12 + 13, y: cy, width: textWidth, height: px(size.height))
                cy += px(size.height) + 6
                used = max(used, size.width)
                let clamp = UIFontMetrics(forTextStyle: .body).scaledValue(for: 92)
                let long = contentHeight > clamp + 4
                clamped = long && !row.collapsed
                if clamped { contentHeight = clamp }
                body = CGRect(x: 12 + 13, y: cy, width: textWidth, height: contentHeight)
                cy += contentHeight
                if long {
                    let title = moreTitle(row.collapsed ? "Show less" : "Show more", expand: !row.collapsed, dark: row.dark)
                    let size = TextMeasure.size(title, width: textWidth)
                    cy += 6
                    more = CGRect(x: 12 + 13, y: cy, width: size.width, height: px(size.height))
                    cy += px(size.height)
                    used = max(used, size.width)
                }
                cy += 10
                surface = CGRect(x: 12, y: y, width: min(ceil(used), textWidth) + 26, height: cy - y)
                y = cy
            } else if row.ruled {
                // Thinking pads its rule by 2 more.
                let pad: CGFloat = row.thinking ? 2 : 0
                rule = CGRect(x: 12, y: y + pad, width: 1, height: contentHeight + 4)
                body = CGRect(x: 12 + 12, y: y + pad + 2, width: textWidth, height: contentHeight)
                y += contentHeight + 4 + 2 * pad
            } else {
                body = CGRect(x: 12 + 2, y: y, width: textWidth, height: contentHeight)
                y += contentHeight
            }
            if let text = content.footer {
                footerWidth = room
                let size = TextMeasure.size(text, width: room)
                let h = px(size.height)
                y += 4
                let w = ceil(size.width)
                footer = CGRect(x: row.owner ? 12 + room - 2 - w : 12 + 2, y: y, width: w, height: h)
                y += h
            }
            height = px(y)
        }
    }
}

/// Lays text out with TextKit 1, once per text and width: what sizes a row draws it.
@MainActor
enum TextMeasure {
    /// Text laid out at a width.
    @MainActor final class Laid {
        private let storage: NSTextStorage
        private let layout = NSLayoutManager()
        private let container: NSTextContainer
        let size: CGSize

        init(_ text: NSAttributedString, width: CGFloat, lines: Int) {
            let drawn = NSMutableAttributedString(attributedString: text)
            // Links keep the colors they carry: TextKit would draw them blue and underlined.
            var linked = false
            text.enumerateAttribute(.link, in: NSRange(location: 0, length: text.length)) { value, range, _ in
                guard let value else { return }
                linked = true
                drawn.removeAttribute(.link, range: range)
                drawn.addAttribute(TextMeasure.link, value: value, range: range)
            }
            storage = NSTextStorage(attributedString: drawn)
            container = NSTextContainer(size: CGSize(width: width, height: CGFloat.greatestFiniteMagnitude))
            container.lineFragmentPadding = 0
            container.maximumNumberOfLines = lines
            container.lineBreakMode = lines == 1 ? .byTruncatingTail : .byWordWrapping
            layout.addTextContainer(container)
            storage.addLayoutManager(layout)
            layout.ensureLayout(for: container)
            let used = layout.usedRect(for: container)
            // `RichText` lays text with links out in TextKit, as here, and other text in SwiftUI's
            // `Text`, which leaves out the last line's leading: as tall as each draws it there.
            var height = used.height
            if !linked, text.length > 0, let font = text.attribute(.font, at: text.length - 1, effectiveRange: nil) as? UIFont {
                height -= font.leading
            }
            let scale = UIScreen.main.scale
            size = CGSize(width: min(ceil(used.width), width), height: (height * scale).rounded(.up) / scale)
        }

        func draw(at point: CGPoint) {
            let glyphs = layout.glyphRange(for: container)
            layout.drawBackground(forGlyphRange: glyphs, at: point)
            layout.drawGlyphs(forGlyphRange: glyphs, at: point)
        }

        /// The link under a point, if the point is on the link's glyphs.
        func link(at point: CGPoint) -> URL? {
            guard storage.length > 0 else { return nil }
            let glyph = layout.glyphIndex(for: point, in: container)
            let box = layout.boundingRect(forGlyphRange: NSRange(location: glyph, length: 1), in: container)
            guard box.insetBy(dx: -4, dy: -4).contains(point) else { return nil }
            let value = storage.attribute(TextMeasure.link, at: layout.characterIndexForGlyph(at: glyph), effectiveRange: nil)
            return (value as? URL) ?? (value as? String).flatMap(URL.init(string:))
        }
    }

    /// Where laid out text keeps its links.
    nonisolated static let link = NSAttributedString.Key("vendetta.chatLink")

    /// A text by identity (it holds it, so no other text takes its place), at a width.
    private final class Key: NSObject {
        let text: NSAttributedString
        let width: CGFloat
        let lines: Int

        init(_ text: NSAttributedString, _ width: CGFloat, _ lines: Int) {
            self.text = text
            self.width = width
            self.lines = lines
        }

        override var hash: Int { ObjectIdentifier(text).hashValue ^ width.hashValue ^ lines }
        override func isEqual(_ object: Any?) -> Bool {
            guard let other = object as? Key else { return false }
            return other.text === text && other.width == width && other.lines == lines
        }
    }

    private static let laid: NSCache<Key, Laid> = {
        let cache = NSCache<Key, Laid>()
        cache.countLimit = 3000
        return cache
    }()

    /// It laid out at a width, on at most `lines` lines (0: as many as it takes).
    static func lay(_ text: NSAttributedString, width: CGFloat, lines: Int = 0) -> Laid {
        let key = Key(text, width, lines)
        if let hit = laid.object(forKey: key) { return hit }
        let made = Laid(text, width: width, lines: lines)
        laid.setObject(made, forKey: key)
        return made
    }

    static func size(_ text: NSAttributedString, width: CGFloat, lines: Int = 0) -> CGSize {
        lay(text, width: width, lines: lines).size
    }
}

/// Text placed in a view, drawn in strips of a fixed height as they near the screen:
/// a long row's bitmap is made a strip at a time, and a strip keeps its bitmap from row
/// to row, as its size does not change.
final class TextTiles: UIView {
    struct Text {
        var text: NSAttributedString
        var frame: CGRect
        var lines = 0
        /// The width it was laid out at, where its frame is narrower (its used width).
        var width: CGFloat? = nil
        /// What VoiceOver says for it, when not its text.
        var spoken: String? = nil
    }

    /// One strip: the texts crossing it, drawn from its top.
    private final class Tile: UIView {
        var texts: [Text] = []

        override init(frame: CGRect) {
            super.init(frame: frame)
            isOpaque = false
            backgroundColor = .clear
            isUserInteractionEnabled = false
            registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: Tile, _) in view.setNeedsDisplay() }
        }

        required init?(coder: NSCoder) { fatalError() }

        override func draw(_ rect: CGRect) {
            MainActor.assumeIsolated {
                for text in texts {
                    let at = CGPoint(x: text.frame.minX - frame.minX, y: text.frame.minY - frame.minY)
                    TextMeasure.lay(text.text, width: text.width ?? text.frame.width, lines: text.lines).draw(at: at)
                }
            }
        }
    }

    static let side: CGFloat = 256
    private(set) var texts: [Text] = []
    private var tiles: [Tile] = []
    /// The strips drawn for these texts, by index from the top.
    private var shown: [Int: Tile] = [:]

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        clipsToBounds = true
    }

    required init?(coder: NSCoder) { fatalError() }

    func set(_ texts: [Text]) {
        self.texts = texts
        shown = [:]
        for tile in tiles { tile.isHidden = true }
    }

    /// Draws the strips crossing a rect of it not yet drawn.
    func reveal(_ rect: CGRect) {
        let rect = rect.intersection(bounds)
        guard !rect.isNull, !rect.isEmpty, !texts.isEmpty else { return }
        let side = Self.side
        for index in Int(rect.minY / side)...Int((rect.maxY - 0.5) / side) where shown[index] == nil {
            let strip = CGRect(x: 0, y: CGFloat(index) * side, width: bounds.width, height: side)
            let texts = texts.filter { $0.frame.intersects(strip) }
            let tile: Tile
            if let free = tiles.first(where: { $0.isHidden }) {
                tile = free
            } else {
                tile = Tile()
                tiles.append(tile)
                addSubview(tile)
            }
            shown[index] = tile
            tile.isHidden = false
            tile.frame = strip
            tile.texts = texts
            tile.setNeedsDisplay()
        }
    }

    /// The link under a point, in the text drawn there.
    func link(at point: CGPoint) -> URL? {
        MainActor.assumeIsolated {
            for text in texts where text.frame.contains(point) {
                return TextMeasure.lay(text.text, width: text.width ?? text.frame.width, lines: text.lines)
                    .link(at: CGPoint(x: point.x - text.frame.minX, y: point.y - text.frame.minY))
            }
            return nil
        }
    }

    /// Each text, for VoiceOver, in `container`.
    func elements(in container: UIView) -> [UIAccessibilityElement] {
        texts.map { text in
            let element = UIAccessibilityElement(accessibilityContainer: container)
            element.accessibilityLabel = text.spoken ?? text.text.string
            element.accessibilityTraits = .staticText
            element.accessibilityFrameInContainerSpace = convert(text.frame, to: container)
            return element
        }
    }
}
