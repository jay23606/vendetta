import VendettaKit
import SwiftUI
import UIKit

/// Native rendering of agent Markdown: headings, lists, quotes, tables, and
/// scrollable code blocks with copy. Long text shows a part (the start, or for
/// live progress the end) with a control that opens the whole message.
struct MarkdownView: View {
    let text: String
    /// Where it cuts collapsed (`MessageLook`): from the start, or for live
    /// progress from the end; nil, or text too short, never collapses.
    var cut: Collapse? = nil
    var collapsed = false
    /// Without a toggle the whole text shows and cannot collapse.
    var toggle: (() -> Void)? = nil
    /// A device that hides tool calls shows no tool-call lines.
    @Environment(\.hidesToolCalls) private var hidesToolCalls

    var body: some View {
        let rendered = RenderedMarkdown.of(text)
        let range = toggle == nil ? nil : rendered.cut(cut)
        let collapsible = range != nil
        let tail = cut == .end
        let shown = collapsed ? range.map { rendered.blocks[$0] } ?? rendered.blocks[...] : rendered.blocks[...]
        VStack(alignment: .leading, spacing: ChatBubble.gap) {
            if collapsible && collapsed && tail { MoreButton(title: "Earlier updates", expand: true, action: toggle) }
            ForEach(Self.runs(shown, hidingTools: hidesToolCalls), id: \.first!.id) { run in
                if run.count == 1, !run[0].isTool {
                    view(run[0])
                } else {
                    ToolCallRun(calls: run)
                }
            }
            if collapsible && !(collapsed && tail) {
                MoreButton(title: collapsed ? "Show more" : "Show less", expand: collapsed, action: toggle)
            }
        }
    }

    /// Each block on its own, but a run of tool calls together, as one group under a rule.
    static func runs(_ blocks: some Sequence<RenderedMarkdown.Block>, hidingTools: Bool) -> [[RenderedMarkdown.Block]] {
        var runs: [[RenderedMarkdown.Block]] = []
        for block in blocks {
            if block.isTool {
                if hidingTools { continue }
                if let last = runs.last?.last, last.isTool {
                    runs[runs.count - 1].append(block)
                    continue
                }
            }
            runs.append([block])
        }
        return runs
    }

    @ViewBuilder
    func view(_ block: RenderedMarkdown.Block) -> some View {
        switch block.kind {
        case .heading(let level, let text):
            RichText(
                text,
                font: level <= 2 ? TextFont(style: .headline) : TextFont(bold: true)
            )
            .padding(.top, 2)
        case .paragraph(let text):
            RichText(text)
        case .code(let language, let code, let highlighted):
            CodeBlock(language: language, code: code, highlighted: highlighted)
        case .quote(let text):
            HStack(alignment: .top, spacing: 10) {
                RoundedRectangle(cornerRadius: 1).fill(Quiet.rule2).frame(width: 2)
                RichText(text, secondary: true)
            }
        case .list(let items):
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        if let checked = item.checked {
                            Image(systemName: checked ? "checkmark.square.fill" : "square")
                                .foregroundStyle(checked ? Quiet.live : Quiet.muted)
                        } else {
                            Text(item.marker).font(.callout).monospacedDigit().foregroundStyle(Quiet.ink2)
                        }
                        RichText(item.text, secondary: item.checked == true)
                    }
                    .padding(.leading, CGFloat(item.depth) * 16)
                }
            }
        case .table(let header, let rows):
            TableBlock(header: header, rows: rows)
        case .rule:
            Hairline(color: Quiet.rule2)
        case .tool:
            ToolCallRun(calls: [block])
        }
    }
}

private struct HidesToolCallsKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// Tool-call lines (`⏺ Bash(…)`) are left out of replies, as a device that hides tool calls does.
    var hidesToolCalls: Bool {
        get { self[HidesToolCallsKey.self] }
        set { self[HidesToolCallsKey.self] = newValue }
    }
}

struct MoreButton: View {
    var title: String
    var expand = true
    var action: (() -> Void)?

    var body: some View {
        if let action {
            Button {
                Haptics.select()
                withAnimation(.snappy) { action() }
            } label: {
                HStack(spacing: 4) {
                    Text(title)
                    Image(systemName: expand ? "chevron.down" : "chevron.up").font(.caption2.weight(.semibold))
                }
                .secondFont(.medium)
                .foregroundStyle(Quiet.ink2)
            }
            .buttonStyle(.borderless)
            .accessibilityIdentifier("show-more")
        }
    }
}

/// Parsed and styled Markdown, cached by text: rows re-render often, and
/// parsing, inline styling, and highlighting cost more than drawing.
/// Immutable once made, so any thread may make or read one.
final class RenderedMarkdown: @unchecked Sendable {
    struct Block: Identifiable {
        let id: Int
        let kind: Kind

        var isTool: Bool {
            if case .tool = kind { return true }
            return false
        }
    }

    enum Kind {
        case heading(Int, AttributedString)
        case paragraph(AttributedString)
        case code(language: String?, code: String, highlighted: AttributedString)
        case quote(AttributedString)
        case list([Item])
        case table(header: [AttributedString], rows: [[AttributedString]])
        case rule
        case tool(name: String, detail: String?)
    }

    struct Item {
        var marker: String
        var depth: Int
        var checked: Bool?
        var text: AttributedString
    }

    let blocks: [Block]
    /// The blocks that show collapsed, from the start and from the end
    /// (`excerpt::cuts`); nil where it is too short to collapse.
    let start: Range<Int>?
    let end: Range<Int>?
    private static let cache: NSCache<NSString, RenderedMarkdown> = {
        let cache = NSCache<NSString, RenderedMarkdown>()
        cache.countLimit = 1500
        return cache
    }()

    static func isCached(_ text: String) -> Bool { cache.object(forKey: text as NSString) != nil }

    static func of(_ text: String) -> RenderedMarkdown {
        if let hit = cache.object(forKey: text as NSString) { return hit }
        let value = RenderedMarkdown(text)
        cache.setObject(value, forKey: text as NSString)
        return value
    }

    private init(_ text: String) {
        let rendered = Markdown.rendered(text)
        start = rendered.start
        end = rendered.end
        blocks = rendered.blocks.enumerated().map { index, block in
            switch block {
            case .heading(let level, let text):
                return Block(id: index, kind: .heading(level, Self.inline(text)))
            case .paragraph(let text):
                return Block(id: index, kind: .paragraph(Self.inline(text)))
            case .code(let language, let code):
                return Block(id: index, kind: .code(language: language, code: code, highlighted: Highlighter.highlight(code, language: language)))
            case .quote(let text):
                return Block(id: index, kind: .quote(Self.inline(text)))
            case .list(let items):
                return Block(
                    id: index,
                    kind: .list(items.map { Item(marker: $0.marker, depth: $0.depth, checked: $0.checked, text: Self.inline($0.text)) }))
            case .table(let header, let rows):
                return Block(id: index, kind: .table(header: header.map(Self.inline), rows: rows.map { $0.map(Self.inline) }))
            case .rule:
                return Block(id: index, kind: .rule)
            case .tool(let name, let detail):
                return Block(id: index, kind: .tool(name: name, detail: detail))
            }
        }
    }

    /// The blocks that show collapsed where it cuts there.
    func cut(_ cut: Collapse?) -> Range<Int>? {
        switch cut {
        case .start: start
        case .end: end
        case nil: nil
        }
    }

    static func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace, failurePolicy: .returnPartiallyParsedIfPossible)
        guard var value = try? AttributedString(markdown: text, options: options) else {
            return AttributedString(text)
        }
        for run in value.runs where run.inlinePresentationIntent?.contains(.code) == true {
            value[run.range].font = .system(.subheadline, design: .monospaced)
            value[run.range].foregroundColor = Quiet.codeInk
            value[run.range].backgroundColor = Quiet.paper3
        }
        Linkify.apply(&value)
        return value
    }
}

/// Renders messages before they are shown, so a chat opens on text already
/// parsed: in the background as messages arrive, and on every core at once
/// for whatever a chat about to draw still lacks.
enum Prerender {
    private static let queue = DispatchQueue(label: "dev.gngeorgiev.vendetta.prerender", qos: .utility)

    /// What a chat about to open shows of its newest messages, with thinking
    /// and as this device shows tool calls.
    static var options: RowsOptions {
        RowsOptions(
            rows: ChatView.page, showThinking: true,
            showToolCalls: UserDefaults.standard.object(forKey: ChatView.toolCallsKey) as? Bool ?? true,
            showLiveDiffs: UserDefaults.standard.object(forKey: ChatView.liveDiffsKey) as? Bool ?? true)
    }

    /// What the chat's rows render for these shown messages: Markdown, or linked plain text.
    static func texts(_ messages: some Sequence<Message>) -> [(text: String, markdown: Bool)] {
        messages.compactMap { message in
            guard !message.text.isEmpty else { return nil }
            switch message.format {
            case .markdown, .progress: return (message.text, true)
            case .plain, .question: return (message.text, false)
            case .styled, .progressCard, .progressUpdate: return nil
            }
        }
    }

    /// Renders in the background, one at a time, and returns at once: never taking every
    /// core from the main thread as the reader scrolls.
    static func soon(_ messages: [Message]) {
        let work = texts(messages)
        guard !work.isEmpty else { return }
        queue.async {
            for item in work where !cached(item) {
                if item.markdown { _ = RenderedMarkdown.of(item.text) } else { _ = Linkify.plain(item.text) }
            }
        }
    }

    /// Renders what is missing across every core, returning when done.
    static func now(_ messages: some Sequence<Message>) {
        let work = texts(messages).filter { !cached($0) }
        // One is as quick on this thread.
        guard work.count > 1 else { return }
        render(work)
    }

    private static func cached(_ item: (text: String, markdown: Bool)) -> Bool {
        item.markdown ? RenderedMarkdown.isCached(item.text) : Linkify.isCached(item.text)
    }

    private static func render(_ work: [(text: String, markdown: Bool)]) {
        DispatchQueue.concurrentPerform(iterations: work.count) { index in
            let item = work[index]
            if item.markdown { _ = RenderedMarkdown.of(item.text) } else { _ = Linkify.plain(item.text) }
        }
    }
}

struct CodeBlock: View {
    let language: String?
    let code: String
    let highlighted: AttributedString
    @State private var copied = false
    @Environment(\.staticMessages) private var staticMessages

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(language ?? "code").font(.caption).foregroundStyle(Quiet.muted)
                Spacer()
                SwiftUI.Button {
                    UIPasteboard.general.string = code
                    copied = true
                    Haptics.success()
                } label: {
                    Image(systemName: copied ? "checkmark" : "doc.on.doc").font(.footnote).foregroundStyle(Quiet.ink2)
                        .contentTransition(.symbolEffect(.replace))
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("Copy code")
            }
            .padding(.horizontal, 12)
            .padding(.top, 8)
            Scrolling(horizontal: !staticMessages) {
                Text(highlighted)
                    .font(.system(.footnote, design: .monospaced))
                    .padding(.horizontal, 12)
                    .padding(.top, 6)
                    .padding(.bottom, 12)
                    .fixedSize(horizontal: true, vertical: false)
            }
        }
        .chatCard(Quiet.codeGround)
        .task(id: copied) {
            if copied {
                try? await Task.sleep(nanoseconds: 1_500_000_000)
                copied = false
            }
        }
    }
}

/// Light keyword, string, number, and comment coloring, as the kit runs it
/// (`crates/kit/src/highlight.rs`); rendered once per text, off the scroll.
enum Highlighter {
    static func highlight(_ code: String, language: String?) -> AttributedString {
        var result = AttributedString()
        for token in codeTokens(code: code, language: language) {
            var value = AttributedString(token.text)
            switch token.kind {
            case .plain: break
            case .keyword: value.foregroundColor = Quiet.codeKeyword
            case .string: value.foregroundColor = Quiet.codeString
            case .number: value.foregroundColor = Quiet.codeNumber
            case .type: value.foregroundColor = Quiet.codeType
            case .comment: value.foregroundColor = Quiet.muted
            }
            result.append(value)
        }
        return result
    }
}

/// Content that scrolls sideways, or, for messages only shown, sits clipped where it is.
struct Scrolling<Content: View>: View {
    var horizontal: Bool
    @ViewBuilder var content: Content

    var body: some View {
        if horizontal {
            ScrollView(.horizontal, showsIndicators: false) { content }
        } else {
            content.frame(maxWidth: .infinity, alignment: .leading).clipped()
        }
    }
}

struct TableBlock: View {
    let header: [AttributedString]
    let rows: [[AttributedString]]
    @Environment(\.staticMessages) private var staticMessages

    var body: some View {
        Scrolling(horizontal: !staticMessages) {
            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 6) {
                GridRow {
                    ForEach(Array(header.enumerated()), id: \.offset) { _, cell in
                        Text(cell).font(.footnote.weight(.semibold)).foregroundStyle(Quiet.ink2)
                    }
                }
                Hairline(color: Quiet.rule2)
                ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                    GridRow {
                        ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                            Text(cell).font(.footnote)
                        }
                    }
                }
            }
            .padding(12)
        }
        // As tall as the table, not as tall as the space offered.
        .fixedSize(horizontal: false, vertical: true)
        .chatCard(Quiet.paper)
    }
}

/// A tool call's icon, by what its tool does as the shared kit tells: a
/// terminal for commands, a page for reading, a pencil for edits, a
/// magnifier for searches, a globe for the web. A thin outline in the colour
/// of its kind of work, never the filled disc of a state.
struct ToolIcon: View {
    let name: String
    static let side: CGFloat = 16

    static func symbol(_ kind: WireWorkKind) -> String {
        switch kind {
        case .read: "doc.text"
        case .edit: "pencil"
        case .run: "terminal"
        case .web: "globe"
        case .agent: "person.2"
        case .other: "wrench.and.screwdriver"
        case .think: thinking
        }
    }

    static let thinking = "brain"

    /// The pencil's lines stand alone, so it is drawn heavier to weigh as much as the outlines beside it.
    static func heavy(_ symbol: String) -> Bool { symbol == "pencil" }

    static func symbol(_ kind: ToolKind) -> String {
        switch kind {
        case .terminal: "terminal"
        case .read: "doc.text"
        case .edit: "pencil"
        case .search: "magnifyingglass"
        case .web: "globe"
        case .agent: "person.2"
        case .todo: "checklist"
        case .other: "wrench.and.screwdriver"
        }
    }

    /// How much larger icons beside words stand at the owner's text size, as `StateGlyph` does.
    @MainActor static var scale: CGFloat { min(UIFontMetrics(forTextStyle: .body).scaledValue(for: 100) / 100, 2) }

    var body: some View {
        let kind = ToolCalls.kind(name)
        KindIcon(symbol: Self.symbol(kind), color: Color(uiColor: Quiet.kindUI(kind)))
    }
}

/// An outline icon in the column a tool's icon has, growing with the words after it.
struct KindIcon: View {
    let symbol: String
    let color: Color
    var size: CGFloat = 13
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    var body: some View {
        let side = ToolIcon.side * min(scale, 2)
        Image(systemName: symbol)
            .symbolSize(size, ToolIcon.heavy(symbol) ? .bold : .regular)
            .foregroundStyle(color)
            .frame(width: side, height: side)
            .accessibilityHidden(true)
    }
}

/// A run of tool calls in a reply, one compact line each.
struct ToolCallRun: View {
    let calls: [RenderedMarkdown.Block]

    var body: some View {
        VStack(alignment: .leading, spacing: ToolCallLine.gap) {
            ForEach(calls) { block in
                if case .tool(let name, let detail) = block.kind {
                    ToolCallLine(name: name, detail: detail)
                }
            }
        }
    }
}

extension View {
    /// A block set apart in a chat: its ground, a hairline edge, and the corners every card has.
    func chatCard(_ ground: Color = Quiet.paper2, edge: Color = Quiet.rule) -> some View {
        let shape = RoundedRectangle(cornerRadius: Quiet.Metrics.cardRadius, style: .continuous)
        return background(ground, in: shape).clipShape(shape).overlay(shape.strokeBorder(edge, lineWidth: 1))
    }
}

struct ToolCallLine: View {
    /// Between one line and the next.
    static let gap: CGFloat = 6
    let name: String
    let detail: String?

    var body: some View {
        // What the tool does as its icon, its name in ink, what it was given in the code font.
        HStack(alignment: .center, spacing: 8) {
            ToolIcon(name: name)
            (Text(name).foregroundColor(Quiet.ink)
                + Text(detail.map { "  \($0)" } ?? "").font(.system(.footnote, design: .monospaced))
                .foregroundColor(Quiet.ink2))
                .secondFont()
                .lineLimit(1)
                .truncationMode(.tail)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(detail.map { "\(name): \($0)" } ?? name)
    }
}
