import SwiftUI
import UIKit
import VendettaKit

/// The chat's common rows drawn by UIKit: a message's text (plain, styled, or Markdown
/// of paragraphs, headings, lists, quotes, rules, tool calls, code, and tables), as a
/// reply on the page, the owner's prompt on its surface, a turn's working line under its
/// rule, or a card sent in the owner's place; with the message it replies to, its day,
/// its time and delivery, a Progress update, and Show more. One layout sizes and places
/// it (`Layout`), so a row is measured off screen exactly as it draws, without a SwiftUI
/// graph. Everything else a chat shows stays SwiftUI (`ChatCell`).
enum ChatBubble {
    /// A row UIKit draws: one message and what draws around it.
    struct Row: Equatable {
        let message: Message
        /// How it draws (its run, quote, cut and footer), as the kit decides it.
        let look: MessageLook
        /// The day it starts on, where the row before it ends on another.
        let day: Date?
        /// Its text collapsed, a card sent in the owner's place opened, or its thinking opened.
        let collapsed: Bool
        let hidesToolCalls: Bool
        /// Drawn in dark mode (`Color.app`, tinted symbol images, highlighted code).
        let dark: Bool
        /// The chat that sent a card in the owner's place, when it is listed: its name opens it.
        let sender: String?
        /// A plan's items still in the chat's current plan: they take a reply.
        let replies: Set<String>
        /// The chats its plan's items link to, by their names here.
        let names: [String: String]

        /// A message as a common row, or nil for one only SwiftUI draws: media, questions,
        /// approvals, Progress cards, thinking, the working turn, and the like.
        init?(
            message: Message, look: MessageLook, day: Date?, collapsed: Bool, active: Bool,
            hidesToolCalls: Bool, dark: Bool = false, sender: String?, replies: Set<String> = [], names: [String: String] = [:]
        ) {
            guard message.kind == .text, message.blobs.isEmpty, message.marks?.isEmpty ?? true,
                message.pageMarks?.isEmpty ?? true, message.note == nil,
                message.timer == nil, message.alert == nil, message.answered == nil, message.question == nil,
                message.approval == nil, message.secret == nil, message.edits?.isEmpty ?? true, message.parts?.allSatisfy { $0.kind == .text } ?? true, message.refusal == nil, message.buttons.isEmpty,
                !message.replyPrompt, message.page == nil, message.progressItem == nil,
                !message.isResolvedQuestion
            else { return nil }
            // A card in the owner's place is the owner's message from someone else.
            if message.origin != nil && message.from != .owner { return nil }
            switch message.format {
            case .plain, .styled, .markdown: break
            case .progressUpdate: if message.progressUpdate == nil { return nil }
            case .progressCard: if message.progress == nil { return nil }
            // The working turn's line moves as it works.
            case .progress: if active { return nil }
            default: return nil
            }
            if message.format != .progressUpdate && message.progressUpdate != nil { return nil }
            if message.format != .progressCard && message.progress != nil { return nil }
            if message.isOwn {
                // Marks it draws as images; receipts and failures act, and stay SwiftUI's.
                guard message.receipt == nil else { return nil }
                switch message.delivery {
                case nil, .sending, .queued, .delivered, .accepted: break
                default: return nil
                }
            }
            self.message = message
            self.look = look
            self.day = day
            self.collapsed = collapsed
            self.hidesToolCalls = hidesToolCalls
            self.dark = dark
            self.sender = message.origin != nil ? sender : nil
            self.replies = message.format == .progressCard ? replies : []
            self.names = message.format == .progressCard ? names : [:]
        }

        var first: Bool { look.first }
        var last: Bool { look.last }
        var owner: Bool { message.isOwn }
        var origin: WireOrigin? { message.from == .owner ? message.origin : nil }
        /// A turn's working line, under the thin rule.
        var ruled: Bool {
            thinking || message.format == .progress || message.format == .progressUpdate || message.format == .progressCard
                || (!owner && message.step == true)
        }
        /// Its text's ink: quieter on a turn's working lines.
        var ink: UIColor { ruled ? Quiet.ink2UI : Quiet.inkUI }
        /// Its thinking, on three lines until opened, under thinking's purple rule.
        var thinking: Bool { message.isThinking == true && message.origin == nil }
    }

    /// What the chat does for a row's taps and menus.
    struct Actions {
        var reply: @MainActor (Message) -> Void
        var read: @MainActor (Message) -> Void
        var toggle: @MainActor (String) -> Void
        /// Opens or closes a thought.
        var think: @MainActor (String) -> Void
        var listen: @MainActor (Message) -> Void
        /// Opens a link in the chat (a reference, with the refs naming its chat, or a plugin's page);
        /// false leaves it to the system.
        var open: @MainActor (URL, [WireRef]?) -> Bool
        /// Opens a chat by its key.
        var chat: @MainActor (String) -> Void
        /// Quotes a plan's item in the composer.
        var replyItem: @MainActor (ProgressReply) -> Void
    }

    // MARK: Parts

    /// One part of a row's content, top to bottom.
    enum Part {
        case kicker(NSAttributedString)
        case text(NSAttributedString, top: CGFloat)
        /// Text on at most so many lines.
        case lines(NSAttributedString, Int)
        case quote(NSAttributedString)
        case list([(marker: NSAttributedString, indent: CGFloat, text: NSAttributedString)])
        case tools([NSAttributedString])
        case code(language: NSAttributedString, code: NSAttributedString, raw: String)
        case table([[NSAttributedString]])
        case changes([(mark: NSAttributedString, text: NSAttributedString)])
        /// A plan's phases, as `ProgressList` draws them.
        case plan([Phase])
        case rule
        case more(title: String, expand: Bool)
    }

    /// A plan's phase: its name, when the plan has several, and its items.
    struct Phase {
        let name: NSAttributedString?
        let steps: [Step]
    }

    struct Step {
        let plan: String
        let id: String
        let status: QuietStep.Status
        let text: NSAttributedString
        let spoken: String
        /// It takes a reply, quoting this.
        let reply: Bool
        let last: Bool
        /// Under its text: the chat doing it, and its changes.
        let links: [StepLink]
    }

    struct StepLink {
        let title: NSAttributedString
        let url: URL
        let refs: [WireRef]?
        let identifier: String
    }

    /// A row's content and how tall it is at a width: worked out once per look.
    @MainActor
    final class Content {
        let quote: NSAttributedString?
        /// A card's label: its kind's icon, its lead, and its sender's name.
        let label: NSAttributedString?
        let parts: [Part]
        /// Under the card's clamped text: Show more or less.
        let more: (title: String, expand: Bool)?
        let footer: NSAttributedString?
        /// Its layouts by width, and by what draws above it.
        private var sizes: [Size: Layout] = [:]

        private struct Size: Hashable {
            let width: CGFloat
            let first: Bool
            let day: Date?
        }

        init(quote: NSAttributedString?, label: NSAttributedString?, parts: [Part], more: (String, Bool)?, footer: NSAttributedString?) {
            self.quote = quote
            self.label = label
            self.parts = parts
            self.more = more.map { (title: $0.0, expand: $0.1) }
            self.footer = footer
        }

        /// Lays it out at a width; whether it was not laid out yet.
        func prepare(_ row: Row, width: CGFloat) -> Bool {
            guard sizes[Size(width: width, first: row.first, day: row.day)] == nil else { return false }
            _ = layout(row, width: width)
            return true
        }

        func layout(_ row: Row, width: CGFloat) -> Layout {
            let size = Size(width: width, first: row.first, day: row.day)
            if let layout = sizes[size] { return layout }
            let layout = Layout(row, self, width: width)
            sizes[size] = layout
            return layout
        }
    }

    private static let contents: NSCache<NSString, Content> = {
        let cache = NSCache<NSString, Content>()
        cache.countLimit = 600
        return cache
    }()

    /// A row's content as it draws now, in this text size, scheme, and accent.
    @MainActor static func content(_ row: Row) -> Content {
        let size = UIApplication.shared.preferredContentSizeCategory.rawValue
        let message = row.message
        let key = """
            \(message.id)|\(message.revision)|\(message.text.hashValue)|\(row.collapsed)|\(row.hidesToolCalls)|\(row.look.footer)|\(row.look.edited)|\
            \(message.delivery?.rawValue ?? "")|\(row.look.quoteFrom ?? "")|\(row.look.quote ?? "")|\(row.sender ?? "")|\(row.replies.sorted())|\(row.names.sorted { $0.key < $1.key }.map(\.value))|\(size)|\(row.dark)|\
            \(uiColor(Color.app, dark: row.dark).hexKey)
            """ as NSString
        if let hit = contents.object(forKey: key) { return hit }
        let content = make(row)
        contents.setObject(content, forKey: key)
        return content
    }

    /// UIKit's `NSKernAttributeName` for Apple and `isim`.
    private static let kern: NSAttributedString.Key = {
        #if !(targetEnvironment(simulator) && arch(x86_64))
            .kern
        #else
            NSAttributedString.Key("NSKern")
        #endif
    }()

    @MainActor private static func uiColor(_ color: Color, dark: Bool) -> UIColor {
        var env = EnvironmentValues()
        env.colorScheme = dark ? .dark : .light
        let resolved = color.resolve(in: env)
        return UIColor(red: CGFloat(resolved.red), green: CGFloat(resolved.green), blue: CGFloat(resolved.blue), alpha: CGFloat(resolved.opacity))
    }

    @MainActor private static func traits(dark: Bool) -> UITraitCollection {
        UITraitCollection(userInterfaceStyle: dark ? .dark : .light)
    }

    @MainActor private static func make(_ row: Row) -> Content {
        let message = row.message
        let dark = row.dark
        let quote = row.look.quote.map { text in
            let caption = UIFont.preferredFont(forTextStyle: .caption1)
            let line = NSMutableAttributedString()
            if let from = row.look.quoteFrom {
                line.append(NSAttributedString(string: from + " ", attributes: [
                    .font: caption.withTraits(.traitBold), .foregroundColor: Quiet.mutedUI,
                ]))
            }
            line.append(NSAttributedString(string: text, attributes: [.font: caption, .foregroundColor: Quiet.mutedUI]))
            return line as NSAttributedString
        }
        let footer = row.look.footer ? footer(message, edited: row.look.edited, dark: dark) : nil
        if let origin = row.origin {
            let parts = message.format == .markdown ? markdown(row, cut: nil) : [.text(rich(linked(message.text, message), ink: row.ink, dark: dark), top: 0)]
            return Content(quote: quote, label: label(origin, sender: row.sender, dark: dark), parts: parts, more: nil, footer: footer)
        }
        if row.thinking {
            let kicker = NSMutableAttributedString(attributedString: symbol("brain", kickerFont, thinkingUI, dark: dark))
            kicker.append(NSAttributedString(string: " Thinking", attributes: [.font: kickerFont, .foregroundColor: thinkingUI]))
            let text = RichText.uiKit(
                RenderedMarkdown.inline(message.text), font: TextFont(style: .callout), color: Quiet.mutedUI, link: uiColor(Color.app, dark: dark),
                underline: false)
            return Content(quote: quote, label: nil, parts: [.kicker(kicker), .lines(text, row.collapsed ? 0 : 3)], more: nil, footer: footer)
        }
        switch message.format {
        case .progressCard:
            let progress = message.progress!
            return Content(
                quote: quote, label: nil, parts: [heading(progress.summary.done, progress.summary.total), .plan(plan(progress, row))],
                more: nil, footer: footer)
        case .progressUpdate:
            return Content(quote: quote, label: nil, parts: changes(message.progressUpdate!, dark: dark), more: nil, footer: footer)
        case .markdown:
            return Content(quote: quote, label: nil, parts: markdown(row, cut: row.look.collapse), more: nil, footer: footer)
        case .progress:
            var parts: [Part] = [.kicker(NSAttributedString(string: "Activity", attributes: [.font: kickerFont, .foregroundColor: Quiet.mutedUI]))]
            if !message.text.isEmpty { parts += markdown(row, cut: row.look.collapse, dim: true) }
            return Content(quote: quote, label: nil, parts: parts, more: nil, footer: footer)
        case .styled:
            return Content(quote: quote, label: nil, parts: long(message.text, row) { rich(styled($0, bold: message.bold), ink: row.ink, dark: dark) }, more: nil, footer: footer)
        default:
            return Content(quote: quote, label: nil, parts: long(message.text, row) { rich(linked($0, message), ink: row.ink, dark: dark) }, more: nil, footer: footer)
        }
    }

    /// As `RichText` draws it, in a row's ink; a secondary text at 60%.
    @MainActor private static func rich(_ value: AttributedString, _ font: TextFont = .body, secondary: Bool = false, ink: UIColor, dark: Bool)
        -> NSAttributedString
    {
        RichText.uiKit(value, font: font, color: secondary ? ink.withAlphaComponent(0.6) : ink, link: uiColor(Color.app, dark: dark), underline: false)
    }

    private static func linked(_ text: String, _ message: Message) -> AttributedString {
        guard let mentions = message.mentions, !mentions.isEmpty else { return Linkify.plain(text) }
        return Linkify.mentioned(text, mentions)
    }

    /// Markdown as `MarkdownView` draws it, its start (or end) with Show more once it is long.
    @MainActor private static func markdown(_ row: Row, cut: Collapse?, dim: Bool = false) -> [Part] {
        let rendered = RenderedMarkdown.of(row.message.text)
        let range = rendered.cut(cut)
        let collapsible = range != nil
        let tail = cut == .end
        var parts: [Part] = []
        if collapsible && row.collapsed && tail { parts.append(.more(title: "Earlier updates", expand: true)) }
        let shown = row.collapsed ? range.map { rendered.blocks[$0] } ?? rendered.blocks[...] : rendered.blocks[...]
        for run in MarkdownView.runs(shown, hidingTools: row.hidesToolCalls) {
            if run.count > 1 || run[0].isTool {
                parts.append(.tools(run.compactMap { block in
                    guard case .tool(let name, let detail) = block.kind else { return nil }
                    return toolLine(name, detail, dark: row.dark)
                }))
                continue
            }
            switch run[0].kind {
            case .heading(let level, let text):
                let font = level == 1 ? TextFont(style: .title3, bold: true)
                    : level == 2 ? TextFont(style: .headline) : TextFont(style: .subheadline, bold: true)
                parts.append(.text(rich(text, font, ink: row.ink, dark: row.dark), top: 2))
            case .paragraph(let text):
                parts.append(.text(rich(text, ink: row.ink, dark: row.dark), top: 0))
            case .quote(let text):
                parts.append(.quote(rich(text, dim ? TextFont(style: .callout, italic: true) : .body, secondary: true, ink: row.ink, dark: row.dark)))
            case .list(let items):
                parts.append(.list(items.map { item in (marker(item, dark: row.dark), CGFloat(item.depth) * 16, rich(item.text, ink: row.ink, dark: row.dark)) }))
            case .code(let language, let code, let highlighted):
                let caption = UIFont.preferredFont(forTextStyle: .caption1)
                parts.append(.code(
                    language: NSAttributedString(string: language ?? "code", attributes: [
                        .font: UIFont.monospacedSystemFont(ofSize: caption.pointSize, weight: .regular), .foregroundColor: UIColor.secondaryLabel,
                    ]),
                    code: monospaced(highlighted, dark: row.dark), raw: code))
            case .table(let header, let rows):
                let footnote = UIFont.preferredFont(forTextStyle: .footnote)
                func cells(_ cells: [AttributedString], bold: Bool) -> [NSAttributedString] {
                    cells.map { rich($0, TextFont(style: .footnote, bold: bold), ink: row.ink, dark: row.dark) }
                }
                _ = footnote
                parts.append(.table([cells(header, bold: true)] + rows.map { cells($0, bold: false) }))
            case .rule:
                parts.append(.rule)
            case .tool:
                break
            }
        }
        if collapsible && !(row.collapsed && tail) {
            parts.append(.more(title: row.collapsed ? "Show more" : "Show less", expand: row.collapsed))
        }
        return parts
    }

    /// Plain text, its start with Show more once it is long.
    @MainActor private static func long(_ text: String, _ row: Row, _ draw: (String) -> NSAttributedString) -> [Part] {
        guard let short = row.look.short else { return [.text(draw(text), top: 0)] }
        let shown = row.collapsed ? short : text
        return [.text(draw(shown), top: 0), .more(title: row.collapsed ? "Show more" : "Show less", expand: row.collapsed)]
    }

    /// Highlighted code in the footnote's monospaced face, its colors as UIKit's.
    @MainActor private static func monospaced(_ value: AttributedString, dark: Bool) -> NSAttributedString {
        let footnote = UIFont.preferredFont(forTextStyle: .footnote)
        let font = UIFont.monospacedSystemFont(ofSize: footnote.pointSize, weight: .regular)
        let result = NSMutableAttributedString()
        for run in value.runs {
            let color = run.foregroundColor.map { uiColor($0, dark: dark) } ?? Quiet.inkUI
            result.append(NSAttributedString(string: String(value[run.range].characters), attributes: [.font: font, .foregroundColor: color]))
        }
        return result
    }

    @MainActor private static func marker(_ item: RenderedMarkdown.Item, dark: Bool) -> NSAttributedString {
        let body = TextFont.body.uiKit
        if let checked = item.checked {
            let tint = UIColor.systemGreen.resolvedColor(with: traits(dark: dark))
            let secondary = UIColor.secondaryLabel.resolvedColor(with: traits(dark: dark))
            let image = UIImage(systemName: checked ? "checkmark.square.fill" : "square", withConfiguration: UIImage.SymbolConfiguration(font: body))?
                .withTintColor(checked ? tint : secondary, renderingMode: .alwaysOriginal)
            return NSAttributedString(attachment: NSTextAttachment(image: image ?? UIImage()))
        }
        let mono = UIFont.monospacedDigitSystemFont(ofSize: body.pointSize, weight: .regular)
        return NSAttributedString(string: item.marker, attributes: [.font: mono, .foregroundColor: UIColor.secondaryLabel])
    }

    /// An SF Symbol in a line of text, centered on its capitals.
    @MainActor private static func symbol(_ name: String, _ font: UIFont, _ color: UIColor, width: CGFloat? = nil, dark: Bool = false) -> NSAttributedString {
        let resolved = color.resolvedColor(with: traits(dark: dark))
        guard let image = UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(font: font))?
            .withTintColor(resolved, renderingMode: .alwaysOriginal)
        else { return NSAttributedString() }
        let attachment = NSTextAttachment(image: image)
        let side = width ?? image.size.width
        attachment.bounds = CGRect(x: 0, y: (font.capHeight - image.size.height) / 2, width: side, height: image.size.height)
        return NSAttributedString(attachment: attachment)
    }

    @MainActor private static func toolLine(_ name: String, _ detail: String?, dark: Bool) -> NSAttributedString {
        let callout = UIFont.preferredFont(forTextStyle: .callout)
        let line = NSMutableAttributedString(attributedString: symbol(
            ToolIcon.symbol(ToolCalls.kind(name)), .systemFont(ofSize: 11, weight: .medium), Quiet.mutedUI, width: ToolIcon.side, dark: dark))
        line.append(NSAttributedString(string: " ", attributes: [.font: callout, kern: 2]))
        line.append(NSAttributedString(string: name, attributes: [
            .font: UIFont.systemFont(ofSize: callout.pointSize, weight: .medium), .foregroundColor: Quiet.inkUI,
        ]))
        if let detail {
            let footnote = UIFont.preferredFont(forTextStyle: .footnote)
            line.append(NSAttributedString(string: "(\(detail))", attributes: [
                .font: UIFont.monospacedSystemFont(ofSize: footnote.pointSize, weight: .regular), .foregroundColor: Quiet.mutedUI,
            ]))
        }
        return line
    }

    /// `ProgressHeading`: the word, 6 points, then the figures.
    @MainActor private static func heading(_ done: UInt32, _ total: UInt32) -> Part {
        let heading = NSMutableAttributedString(string: "Progress", attributes: [.font: kickerFont, .foregroundColor: Quiet.mutedUI])
        heading.addAttribute(kern, value: 6, range: NSRange(location: heading.length - 1, length: 1))
        heading.append(NSAttributedString(string: "\(done)/\(total)", attributes: [.font: timeFont, .foregroundColor: Quiet.mutedUI]))
        return .kicker(heading)
    }

    /// A plan's items as `ProgressItemRow` draws them, under their phases' names when there are several.
    @MainActor private static func plan(_ progress: WireProgress, _ row: Row) -> [Phase] {
        let subheadline = UIFont.preferredFont(forTextStyle: .subheadline)
        let section = UIFont.systemFont(ofSize: subheadline.pointSize, weight: .semibold)
        return progress.phases.map { phase in
            let name = progress.phases.count > 1 && !phase.name.isEmpty
                ? NSAttributedString(string: phase.name, attributes: [.font: section, .foregroundColor: Quiet.mutedUI]) : nil
            let steps = phase.items.enumerated().map { index, item in
                let ink: UIColor = switch item.status {
                case .done, .abandoned: Quiet.mutedUI
                case .active: Quiet.inkUI
                case .blocked: Quiet.alarmUI
                case .pending: Quiet.ink2UI
                }
                var attributes: [NSAttributedString.Key: Any] = [.font: subheadline, .foregroundColor: ink]
                if item.status == .abandoned {
                    attributes[.strikethroughStyle] = NSUnderlineStyle.single.rawValue
                    attributes[.strikethroughColor] = Quiet.mutedUI
                }
                return Step(
                    plan: progress.id, id: item.id, status: QuietStep.Status(item.status),
                    text: NSAttributedString(string: item.text, attributes: attributes), spoken: "\(item.text), \(item.status.spoken)",
                    reply: row.replies.contains(item.id), last: index == phase.items.count - 1, links: links(item, row))
            }
            return Phase(name: name, steps: steps)
        }
    }

    /// An item's links as `ProgressLinkLabel` draws them: a small icon and its words, muted.
    @MainActor private static func links(_ item: WireProgressItem, _ row: Row) -> [StepLink] {
        func title(_ icon: String, _ words: String) -> NSAttributedString {
            let footnote = UIFont.preferredFont(forTextStyle: .footnote)
            let line = NSMutableAttributedString(attributedString: symbol(icon, .preferredFont(forTextStyle: .caption2), Quiet.mutedUI, dark: row.dark))
            line.append(NSAttributedString(string: " ", attributes: [.font: footnote, kern: 4 - (" " as NSString).size(withAttributes: [.font: footnote]).width]))
            line.append(NSAttributedString(string: words, attributes: [.font: footnote, .foregroundColor: Quiet.mutedUI]))
            return line
        }
        var links: [StepLink] = []
        if let link = item.link, let url = URL(string: link.link), let reference = Reference.of(link: link.link) {
            let chat = link.topic.flatMap { row.names[$0] } ?? "Agent"
            links.append(StepLink(
                title: title(reference.anchor == nil ? "bubble.left" : "arrowshape.turn.up.left", link.anchor == nil ? chat : "Reply in \(chat)"),
                url: url, refs: [link], identifier: "progress-link-\(item.id)"))
        }
        if let change = item.change, let url = URL(string: change), PageMarks.link(url) != nil {
            links.append(StepLink(title: title("plus.forwardslash.minus", "Changes"), url: url, refs: nil, identifier: "progress-change-\(item.id)"))
        }
        return links
    }

    /// A Progress update as `ProgressUpdateLine` draws it: its count, then each change.
    @MainActor private static func changes(_ update: WireProgressUpdate, dark: Bool) -> [Part] {
        let caption = UIFont.systemFont(ofSize: UIFont.preferredFont(forTextStyle: .caption1).pointSize, weight: .semibold)
        let subheadline = UIFont.preferredFont(forTextStyle: .subheadline)
        let lines = update.changes.map { change -> (mark: NSAttributedString, text: NSAttributedString) in
            let (name, color): (String, UIColor) = switch change.kind {
            case .added: ("plus", Quiet.ink2UI)
            case .removed: ("minus", Quiet.mutedUI)
            case .done: ("checkmark", Quiet.ink2UI)
            case .started: ("play.fill", Quiet.liveUI)
            case .pending: ("circle", Quiet.mutedUI)
            case .blocked: ("exclamationmark.triangle", Quiet.alarmUI)
            case .abandoned: ("slash.circle", Quiet.mutedUI)
            }
            let gone = change.kind == .removed || change.kind == .abandoned
            var attributes: [NSAttributedString.Key: Any] = [.font: subheadline, .foregroundColor: gone ? Quiet.mutedUI : Quiet.ink2UI]
            if gone { attributes[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
            return (symbol(name, caption, color, width: 14, dark: dark), NSAttributedString(string: change.item.text, attributes: attributes))
        }
        return [heading(update.done, update.total), .changes(lines)]
    }

    /// A card's label as `OriginCard` draws it.
    @MainActor private static func label(_ origin: WireOrigin, sender: String?, dark: Bool) -> NSAttributedString {
        let (lead, name) = origin.label
        let font = kickerFont
        let line = NSMutableAttributedString(attributedString: symbol(OriginCard.symbol(origin.kind), font, Quiet.mutedUI, dark: dark))
        line.append(NSAttributedString(string: " " + lead, attributes: [.font: font, .foregroundColor: Quiet.mutedUI]))
        if let name {
            let bold = UIFont.systemFont(ofSize: font.pointSize, weight: .semibold)
            var attributes: [NSAttributedString.Key: Any] = [.font: bold, .foregroundColor: sender != nil ? uiColor(Color.app, dark: dark) : Quiet.mutedUI]
            if let sender { attributes[.link] = URL(string: "vendetta-chat:\(sender)") }
            line.append(NSAttributedString(string: " " + name, attributes: attributes))
        }
        return line
    }

    private static let times: DateFormatter = {
        let formatter = DateFormatter()
        formatter.setLocalizedDateFormatFromTemplate("jmm")
        return formatter
    }()

    static let thinkingUI = Quiet.thinkingUI

    private static var timeFont: UIFont {
        UIFont.monospacedSystemFont(ofSize: UIFont.preferredFont(forTextStyle: .footnote).pointSize, weight: .regular)
    }

    private static var kickerFont: UIFont {
        UIFont.systemFont(ofSize: UIFont.preferredFont(forTextStyle: .caption1).pointSize, weight: .semibold)
    }

    /// Under the last of a run: from the transcript, edited, its time, and the owner's delivery.
    @MainActor private static func footer(_ message: Message, edited: Bool, dark: Bool) -> NSAttributedString {
        let attributes: [NSAttributedString.Key: Any] = [.font: timeFont, .foregroundColor: Quiet.faintUI]
        let line = NSMutableAttributedString()
        func add(_ part: NSAttributedString) {
            if line.length > 0 { line.append(NSAttributedString(string: " ", attributes: attributes)) }
            line.append(part)
        }
        if message.isHistory { add(symbol("clock.arrow.circlepath", timeFont, Quiet.faintUI, dark: dark)) }
        if edited {
            add(NSAttributedString(string: "edited", attributes: attributes))
        }
        add(NSAttributedString(string: times.string(from: message.date), attributes: attributes))
        if message.isOwn {
            switch message.delivery {
            case .sending: add(symbol("clock", timeFont, Quiet.faintUI, dark: dark))
            case .queued: add(symbol("checkmark", timeFont, Quiet.faintUI, dark: dark))
            case .delivered: add(symbol("checkmark.circle", timeFont, Quiet.faintUI, dark: dark))
            case .accepted: add(symbol("checkmark.circle.fill", timeFont, Quiet.liveUI, dark: dark))
            default: break
            }
        }
        return line
    }

    @MainActor static func dayText(_ date: Date) -> NSAttributedString {
        let footnote = UIFont.preferredFont(forTextStyle: .footnote)
        // Centred, in `DayHeader`'s words.
        let centred = NSMutableParagraphStyle()
        centred.alignment = .center
        return NSAttributedString(string: date.formatted(DayHeader.format), attributes: [
            .font: UIFont.systemFont(ofSize: footnote.pointSize, weight: .medium), .foregroundColor: Quiet.mutedUI,
            .paragraphStyle: centred,
        ])
    }

    /// `MoreButton`'s title and chevron, 4 apart, in the ink around it.
    @MainActor static func moreTitle(_ title: String, expand: Bool, color: UIColor? = nil, dark: Bool = false) -> NSAttributedString {
        let color = color ?? uiColor(Color.app, dark: dark)
        let subheadline = UIFont.preferredFont(forTextStyle: .subheadline)
        let font = UIFont.systemFont(ofSize: subheadline.pointSize, weight: .semibold)
        let line = NSMutableAttributedString(string: title, attributes: [.font: font, .foregroundColor: color])
        line.addAttribute(kern, value: 4, range: NSRange(location: line.length - 1, length: 1))
        let caption = UIFont.systemFont(ofSize: UIFont.preferredFont(forTextStyle: .caption1).pointSize, weight: .semibold)
        line.append(symbol(expand ? "chevron.down" : "chevron.up", caption, color, dark: dark))
        return line
    }

    @MainActor static func copyIcon(_ copied: Bool) -> UIImage? {
        UIImage(systemName: copied ? "checkmark" : "doc.on.doc", withConfiguration: UIImage.SymbolConfiguration(textStyle: .body))
    }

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
                rule = CGRect(x: 12, y: y + pad, width: row.thinking ? 2 : 1, height: contentHeight + 4)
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

    /// Lays a row out ahead at a width; whether it was not laid out yet.
    @MainActor static func prepare(_ row: Row, width: CGFloat) -> Bool {
        content(row).prepare(row, width: width)
    }

    /// A row's height at the list's width, as its cell draws it.
    @MainActor static func height(_ row: Row, width: CGFloat) -> CGFloat {
        content(row).layout(row, width: width).height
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

/// A common chat row's cell (`ChatBubble`): its text drawn in strips as it nears the
/// screen, its shapes plain views, and views only for what scrolls or takes a tap.
final class ChatBubbleCell: UICollectionViewCell, UIContextMenuInteractionDelegate {
    var id: String?
    private(set) var row: ChatBubble.Row?
    private var content: ChatBubble.Content?
    private var actions: ChatBubble.Actions?
    private let holder = UIView()
    private let surface = UIView()
    private let rule = UIView()
    private let quoteRule = UIView()
    /// The day, the quote, a card's label, the footer: one text each.
    private let day = TextTiles()
    private let quote = TextTiles()
    private let label = TextTiles()
    private let footer = TextTiles()
    /// The content, clipped and faded at its foot while a card is clamped.
    private let body = UIView()
    private let text = TextTiles()
    private let fade = CAGradientLayer()
    private let more = UIButton(type: .system)
    /// The content's shapes, Show more inside it, code and tables that scroll sideways, and Copy, kept for the next row.
    private var shapes: [UIView] = []
    private var buttons: [UIButton] = []
    private var scrolls: [(view: UIScrollView, text: TextTiles)] = []
    private var copies: [UIButton] = []
    private var marks: [StepMark] = []
    private var replies: [UIButton] = []
    /// The plan item each reply button quotes, by its tag.
    private var quoted: [ProgressReply] = []
    private var linkButtons: [UIButton] = []
    /// What each link button opens, by its tag.
    private var linked: [ChatBubble.StepLink] = []
    #if targetEnvironment(simulator) && arch(x86_64)
        /// Hidden labels exposing drawn `TextTiles` strings to `isim`'s view-tree `dump views`.
        private var isimLabels: [UILabel] = []
    #endif

    override init(frame: CGRect) {
        super.init(frame: frame)
        contentView.addSubview(holder)
        surface.backgroundColor = Quiet.paper2UI
        surface.layer.cornerRadius = Quiet.Metrics.insetRadius
        surface.layer.cornerCurve = .continuous
        rule.backgroundColor = Quiet.rule2UI
        quoteRule.backgroundColor = Quiet.rule2UI
        fade.colors = [UIColor.black.cgColor, UIColor.black.cgColor, UIColor.clear.cgColor]
        fade.locations = [0, 0.62, 1]
        body.clipsToBounds = true
        body.addSubview(text)
        more.contentHorizontalAlignment = .leading
        more.accessibilityIdentifier = "show-more"
        more.addTarget(self, action: #selector(toggle), for: .touchUpInside)
        for view in [surface, rule, quoteRule, day, quote, label, body, more, footer] { holder.addSubview(view) }
        holder.addInteraction(UIContextMenuInteraction(delegate: self))
        holder.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped)))
        holder.isAccessibilityElement = false
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (cell: ChatBubbleCell, _) in
            cell.placed = nil
            cell.setNeedsLayout()
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    override var safeAreaInsets: UIEdgeInsets { .zero }

    override func preferredLayoutAttributesFitting(_ attributes: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attributes
    }

    override func prepareForReuse() {
        super.prepareForReuse()
        id = nil
        #if targetEnvironment(simulator) && arch(x86_64)
            for label in isimLabels { label.text = nil }
        #endif
    }

    func show(_ row: ChatBubble.Row, actions: ChatBubble.Actions?) {
        self.row = row
        self.actions = actions
        content = ChatBubble.content(row)
        holder.accessibilityIdentifier = "message-\(row.message.id)"
        placed = nil
        UIView.performWithoutAnimation { place() }
    }

    /// How tall the row draws at its width.
    var drawnHeight: CGFloat? {
        guard let row, let content else { return nil }
        return content.layout(row, width: bounds.width).height
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        place()
    }

    /// Draws the text near the list's screen: what shows, and a strip above and below it.
    func reveal(in list: UIScrollView) {
        let near = list.bounds.insetBy(dx: 0, dy: -TextTiles.side)
        text.reveal(list.convert(near, to: text))
        for scroll in scrolls where !scroll.view.isHidden {
            scroll.text.reveal(list.convert(near, to: scroll.text))
        }
    }

    /// The width the views were last placed at for this row.
    private var placed: CGFloat?

    private func place() {
        holder.frame = contentView.bounds
        guard let row, let content, bounds.width > 0, placed != bounds.width else { return }
        placed = bounds.width
        let layout = content.layout(row, width: bounds.width)
        func put(_ view: TextTiles, _ value: NSAttributedString?, _ frame: CGRect?, lines: Int = 0, width: CGFloat? = nil) {
            guard let value, let frame else {
                view.isHidden = true
                return
            }
            view.isHidden = false
            view.frame = frame
            view.set([.init(text: value, frame: CGRect(origin: .zero, size: frame.size), lines: lines, width: width)])
            view.reveal(view.bounds)
        }
        put(day, row.day.map(ChatBubble.dayText), layout.day)
        put(quote, content.quote, layout.quote, lines: 2, width: layout.quoteWidth)
        put(label, content.label, layout.label, lines: 1)
        put(footer, content.footer, layout.footer, width: layout.footerWidth)
        quoteRule.isHidden = layout.quoteRule == nil
        if let frame = layout.quoteRule { quoteRule.frame = frame }
        surface.isHidden = layout.surface == nil
        if let frame = layout.surface { surface.frame = frame }
        rule.isHidden = layout.rule == nil
        if let frame = layout.rule {
            rule.frame = frame
            rule.backgroundColor = row.thinking ? ChatBubble.thinkingUI : Quiet.rule2UI
        }
        more.isHidden = layout.more == nil
        if let frame = layout.more {
            UIView.performWithoutAnimation {
                more.setAttributedTitle(ChatBubble.moreTitle(row.collapsed ? "Show less" : "Show more", expand: !row.collapsed, dark: row.dark), for: .normal)
                more.layoutIfNeeded()
            }
            more.frame = frame
        }
        body.frame = layout.body
        text.frame = body.bounds
        if layout.clamped {
            fade.frame = body.bounds
            body.layer.mask = fade
        } else {
            body.layer.mask = nil
        }
        placeParts(content, layout)
        if let list = superview as? UIScrollView { reveal(in: list) }
        var elements: [Any] = []
        for view in [day, quote, label] where !view.isHidden { elements += view.elements(in: holder) as [Any] }
        elements += text.elements(in: holder) as [Any]
        for scroll in scrolls where !scroll.view.isHidden { elements += scroll.text.elements(in: holder) as [Any] }
        elements += buttons.filter { !$0.isHidden } as [Any]
        elements += copies.filter { !$0.isHidden } as [Any]
        elements += linkButtons.filter { !$0.isHidden } as [Any]
        elements += replies.filter { !$0.isHidden } as [Any]
        if !more.isHidden { elements.append(more) }
        if !footer.isHidden { elements += footer.elements(in: holder) as [Any] }
        if row.thinking {
            // One element, as SwiftUI combines it, that opens and closes.
            holder.isAccessibilityElement = true
            holder.accessibilityLabel = text.texts.map(\.text.string).joined(separator: ", ")
            holder.accessibilityCustomActions = [
                UIAccessibilityCustomAction(name: row.collapsed ? "Collapse" : "Expand") { [weak self] _ in
                    self?.think()
                    return true
                },
            ]
        } else {
            holder.isAccessibilityElement = false
            holder.accessibilityCustomActions = nil
            holder.accessibilityElements = elements
        }
        #if targetEnvironment(simulator) && arch(x86_64)
            var drawn: [String] = []
            for view in [day, quote, label] where !view.isHidden {
                drawn += view.texts.map { $0.text.string.replacingOccurrences(of: "\n", with: " ") }
            }
            drawn += text.texts.map { $0.text.string.replacingOccurrences(of: "\n", with: " ") }
            for scroll in scrolls where !scroll.view.isHidden {
                drawn += scroll.text.texts.map { $0.text.string.replacingOccurrences(of: "\n", with: " ") }
            }
            if !footer.isHidden {
                drawn += footer.texts.map { $0.text.string.replacingOccurrences(of: "\n", with: " ") }
            }
            while isimLabels.count < drawn.count {
                let l = UILabel()
                l.isHidden = true
                l.isUserInteractionEnabled = false
                contentView.addSubview(l)
                isimLabels.append(l)
            }
            for (index, l) in isimLabels.enumerated() { l.text = index < drawn.count ? drawn[index] : nil }
        #endif
    }

    private func placeParts(_ content: ChatBubble.Content, _ layout: ChatBubble.Layout) {
        var texts: [TextTiles.Text] = []
        var shapeCount = 0, buttonCount = 0, scrollCount = 0, copyCount = 0, markCount = 0
        quoted = []
        linked = []
        func shape(_ frame: CGRect, _ color: UIColor, radius: CGFloat = 0, stroke: UIColor? = nil, in parent: UIView? = nil) {
            if shapeCount == shapes.count {
                let view = UIView()
                view.isUserInteractionEnabled = false
                view.layer.cornerCurve = .continuous
                shapes.append(view)
            }
            let view = shapes[shapeCount]
            let parent = parent ?? body
            if view.superview !== parent { parent.insertSubview(view, at: 0) }
            view.isHidden = false
            view.clipsToBounds = false
            view.frame = frame
            view.backgroundColor = color
            view.layer.cornerRadius = radius
            view.layer.borderWidth = stroke == nil ? 0 : 1
            view.layer.borderColor = stroke?.resolvedColor(with: traitCollection).cgColor
            shapeCount += 1
        }
        /// Content that scrolls sideways, as code and tables do.
        func scroll(_ frame: CGRect, inner: CGSize, top: CGFloat, texts: [TextTiles.Text]) -> UIScrollView {
            if scrollCount == scrolls.count {
                let view = UIScrollView()
                view.showsHorizontalScrollIndicator = false
                let text = TextTiles()
                view.addSubview(text)
                body.addSubview(view)
                scrolls.append((view, text))
            }
            let (view, text) = scrolls[scrollCount]
            view.isHidden = false
            view.frame = CGRect(x: frame.minX, y: frame.minY + top, width: frame.width, height: frame.height - top)
            view.contentSize = inner
            view.contentOffset = .zero
            text.frame = CGRect(origin: .zero, size: inner)
            text.set(texts)
            scrollCount += 1
            return view
        }
        for (part, placed) in zip(content.parts, layout.parts) {
            switch part {
            case .kicker(let value), .text(let value, _):
                texts.append(.init(text: value, frame: placed.frame))
            case .lines(let value, let lines):
                texts.append(.init(text: value, frame: placed.frame, lines: lines))
            case .quote(let value):
                if let frame = placed.bar { shape(frame, UIColor.secondaryLabel.withAlphaComponent(0.5), radius: 1.5) }
                texts.append(.init(text: value, frame: placed.frame))
            case .list(let items):
                for (item, (marker, frame)) in zip(items, zip(placed.markers, placed.items)) {
                    texts.append(.init(text: item.marker, frame: marker, width: layout.columnWidth))
                    texts.append(.init(text: item.text, frame: frame))
                }
            case .changes(let lines):
                for (line, (marker, frame)) in zip(lines, zip(placed.markers, placed.items)) {
                    texts.append(.init(text: line.mark, frame: marker))
                    texts.append(.init(text: line.text, frame: frame))
                }
            case .plan(let phases):
                for (name, frame) in zip(phases.compactMap(\.name), placed.names) { texts.append(.init(text: name, frame: frame)) }
                for frame in placed.joins { shape(frame, Quiet.rule2UI) }
                var taps = placed.taps.makeIterator()
                var links = placed.links.makeIterator()
                for (step, (marker, frame)) in zip(phases.flatMap(\.steps), zip(placed.markers, placed.items)) {
                    if markCount == marks.count {
                        let mark = StepMark()
                        body.addSubview(mark)
                        marks.append(mark)
                    }
                    marks[markCount].isHidden = false
                    marks[markCount].frame = marker
                    marks[markCount].status = step.status
                    markCount += 1
                    texts.append(.init(text: step.text, frame: frame, spoken: step.spoken))
                    for link in step.links {
                        guard let frame = links.next() else { break }
                        if linked.count == linkButtons.count {
                            let button = UIButton(type: .custom)
                            button.contentHorizontalAlignment = .leading
                            button.titleLabel?.lineBreakMode = .byTruncatingTail
                            button.addTarget(self, action: #selector(openLink(_:)), for: .touchUpInside)
                            body.addSubview(button)
                            linkButtons.append(button)
                        }
                        let button = linkButtons[linked.count]
                        button.tag = linked.count
                        button.isHidden = false
                        UIView.performWithoutAnimation {
                            button.setAttributedTitle(link.title, for: .normal)
                            button.layoutIfNeeded()
                        }
                        button.frame = frame
                        button.accessibilityIdentifier = link.identifier
                        linked.append(link)
                    }
                    if step.reply, let tap = taps.next() {
                        if quoted.count == replies.count {
                            let button = UIButton(type: .custom)
                            button.setImage(
                                UIImage(systemName: "arrowshape.turn.up.left", withConfiguration: UIImage.SymbolConfiguration(textStyle: .footnote)),
                                for: .normal)
                            button.tintColor = Quiet.mutedUI
                            button.addTarget(self, action: #selector(replyItem(_:)), for: .touchUpInside)
                            body.addSubview(button)
                            replies.append(button)
                        }
                        let button = replies[quoted.count]
                        button.tag = quoted.count
                        button.isHidden = false
                        button.frame = tap
                        button.accessibilityLabel = "Reply to \(step.text.string)"
                        button.accessibilityIdentifier = "progress-reply-\(step.id)"
                        quoted.append(ProgressReply(plan: step.plan, item: step.id, text: step.text.string))
                    }
                }
            case .tools(let lines):
                if let frame = placed.bar { shape(frame, Quiet.rule2UI) }
                for (line, frame) in zip(lines, placed.items) { texts.append(.init(text: line, frame: frame, lines: 1)) }
            case .code(let language, let code, let raw):
                // A card: its language and Copy on a tinted header, the code under it scrolling sideways.
                let header = placed.bar ?? .zero
                shape(
                    placed.frame, UIColor.systemBackground.withAlphaComponent(0.6), radius: 10,
                    stroke: UIColor.secondaryLabel.withAlphaComponent(0.2))
                let card = shapes[shapeCount - 1]
                card.clipsToBounds = true
                shape(CGRect(origin: .zero, size: header.size), .tertiarySystemFill, in: card)
                texts.append(.init(
                    text: language, frame: CGRect(x: placed.frame.minX + 10, y: placed.frame.minY + 6, width: header.width - 64, height: header.height - 12),
                    lines: 1))
                if copyCount == copies.count {
                    let button = UIButton(type: .system)
                    button.accessibilityLabel = "Copy code"
                    button.addTarget(self, action: #selector(copyCode(_:)), for: .touchUpInside)
                    body.addSubview(button)
                    copies.append(button)
                }
                let button = copies[copyCount]
                button.isHidden = false
                button.tintColor = row?.ink
                button.setImage(ChatBubble.copyIcon(false), for: .normal)
                button.accessibilityValue = raw
                button.frame = CGRect(x: placed.frame.maxX - 44, y: placed.frame.minY, width: 44, height: header.height)
                copyCount += 1
                _ = scroll(placed.frame, inner: placed.inner, top: header.height, texts: [
                    .init(text: code, frame: CGRect(x: 10, y: 10, width: placed.inner.width - 20, height: placed.inner.height - 20), width: 100_000),
                ])
            case .table(let rows):
                shape(placed.frame, .tertiarySystemFill, radius: 10)
                let view = scroll(
                    placed.frame, inner: placed.inner, top: 0,
                    texts: zip(rows.flatMap { $0 }, placed.items).map { .init(text: $0, frame: $1, width: 100_000) })
                for frame in placed.markers { shape(frame, .separator, in: view) }
            case .rule:
                shape(placed.frame, .separator)
            case .more(let title, let expand):
                if buttonCount == buttons.count {
                    let button = UIButton(type: .system)
                    button.contentHorizontalAlignment = .leading
                    button.accessibilityIdentifier = "show-more"
                    button.addTarget(self, action: #selector(toggle), for: .touchUpInside)
                    body.addSubview(button)
                    buttons.append(button)
                }
                let button = buttons[buttonCount]
                button.isHidden = false
                UIView.performWithoutAnimation {
                    button.setAttributedTitle(ChatBubble.moreTitle(title, expand: expand, color: row?.ink ?? Quiet.inkUI, dark: row?.dark ?? false), for: .normal)
                    button.layoutIfNeeded()
                }
                button.frame = placed.frame
                buttonCount += 1
            }
        }
        text.set(texts)
        for view in shapes.dropFirst(shapeCount) { view.isHidden = true }
        for view in buttons.dropFirst(buttonCount) { view.isHidden = true }
        for scroll in scrolls.dropFirst(scrollCount) { scroll.view.isHidden = true }
        for view in copies.dropFirst(copyCount) { view.isHidden = true }
        for view in marks.dropFirst(markCount) { view.isHidden = true }
        for view in replies.dropFirst(quoted.count) { view.isHidden = true }
        for view in linkButtons.dropFirst(linked.count) { view.isHidden = true }
    }

    @objc private func openLink(_ button: UIButton) {
        guard linked.indices.contains(button.tag) else { return }
        Haptics.select()
        let link = linked[button.tag]
        if actions?.open(link.url, link.refs) != true { UIApplication.shared.open(link.url) }
    }

    @objc private func replyItem(_ button: UIButton) {
        guard quoted.indices.contains(button.tag) else { return }
        Haptics.select()
        actions?.replyItem(quoted[button.tag])
    }

    @objc private func toggle() {
        guard let row else { return }
        Haptics.select()
        actions?.toggle(row.message.id)
    }

    @objc private func copyCode(_ button: UIButton) {
        UIPasteboard.general.string = button.accessibilityValue
        Haptics.success()
        button.setImage(ChatBubble.copyIcon(true), for: .normal)
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { [weak button] in button?.setImage(ChatBubble.copyIcon(false), for: .normal) }
    }

    /// The link under a point in the row.
    private func link(at point: CGPoint) -> URL? {
        if !label.isHidden, let url = label.link(at: holder.convert(point, to: label)) { return url }
        guard body.bounds.contains(holder.convert(point, to: body)) else { return nil }
        if let url = text.link(at: holder.convert(point, to: text)) { return url }
        for scroll in scrolls where !scroll.view.isHidden {
            if let url = scroll.text.link(at: holder.convert(point, to: scroll.text)) { return url }
        }
        return nil
    }

    @objc private func tapped(_ recognizer: UITapGestureRecognizer) {
        guard let row else { return }
        if let url = link(at: recognizer.location(in: holder)) {
            open(url, row.message)
        } else if row.thinking {
            think()
        }
    }

    /// A tap anywhere on a thought opens or closes it.
    private func think() {
        guard let row else { return }
        actions?.think(row.message.id)
    }

    private func open(_ url: URL, _ message: Message) {
        if url.scheme == "vendetta-chat" {
            actions?.chat(String(url.absoluteString.dropFirst("vendetta-chat:".count)))
            return
        }
        if actions?.open(url, message.refs) != true { UIApplication.shared.open(url) }
    }

    func contextMenuInteraction(
        _ interaction: UIContextMenuInteraction, configurationForMenuAtLocation location: CGPoint
    ) -> UIContextMenuConfiguration? {
        guard let row else { return nil }
        let message = row.message
        if let url = link(at: location), url.scheme != "vendetta-chat" {
            return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { [weak self] _ in
                UIMenu(children: LinkText.Coordinator.actions(for: url) { self?.open(url, message) })
            }
        }
        let actions = actions
        return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { [weak self] _ in
            var items: [UIMenuElement] = [
                UIAction(title: "Reply", image: UIImage(systemName: "arrowshape.turn.up.left")) { _ in actions?.reply(message) },
            ]
            if message.mayBeSpoken {
                items.append(UIAction(title: "Listen", image: UIImage(systemName: "speaker.wave.2")) { _ in actions?.listen(message) })
            }
            if !message.text.isEmpty {
                items.append(UIAction(title: "Open in Reader", image: UIImage(systemName: "doc.text.magnifyingglass")) { _ in
                    actions?.read(message)
                })
                items.append(UIAction(title: "Copy", image: UIImage(systemName: "doc.on.doc")) { _ in
                    UIPasteboard.general.string = message.text
                })
                let links = message.webLinks
                if links.count == 1, let link = links.first {
                    items.append(UIAction(title: "Copy Link", image: UIImage(systemName: "link")) { _ in UIPasteboard.general.url = link })
                } else if links.count > 1 {
                    items.append(UIMenu(title: "Copy Link", image: UIImage(systemName: "link"), children: links.map { link in
                        UIAction(title: link.absoluteString) { _ in UIPasteboard.general.url = link }
                    }))
                }
                items.append(UIAction(title: "Share", image: UIImage(systemName: "square.and.arrow.up")) { _ in
                    self?.share(message.text)
                })
            }
            return UIMenu(children: items)
        }
    }

    private func share(_ text: String) {
        var responder: UIResponder? = self
        while let current = responder, !(current is UIViewController) { responder = current.next }
        guard let controller = responder as? UIViewController else { return }
        let sheet = UIActivityViewController(activityItems: [text], applicationActivities: nil)
        sheet.popoverPresentationController?.sourceView = holder
        controller.present(sheet, animated: true)
    }
}

/// A plan item's mark, as `StepMarker` draws it: done filled with a check, the current
/// one an arc turning, pending a ring, blocked a ring with `!`, abandoned one crossed out.
final class StepMark: UIView {
    private let ring = CAShapeLayer()
    private let glyph = UIImageView()
    private let bang = UILabel()
    private let bar = UIView()

    var status: QuietStep.Status = .pending {
        didSet { if status != oldValue { update() } }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        isAccessibilityElement = false
        layer.addSublayer(ring)
        ring.lineWidth = 1.5
        ring.lineCap = .round
        glyph.contentMode = .center
        bang.textAlignment = .center
        bang.text = "!"
        for view in [glyph, bang, bar] { addSubview(view) }
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: StepMark, _) in view.update() }
        update()
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        update()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        update()
    }

    private func update() {
        let size = bounds.width
        guard size > 0 else { return }
        // A standalone layer animates each change by itself: the mark changes at once (isim
        // crashed animating the ring's path between shapes); the current step's turn still runs.
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        let traits = traitCollection
        func cg(_ color: UIColor) -> CGColor { color.resolvedColor(with: traits).cgColor }
        ring.frame = bounds
        ring.path = UIBezierPath(ovalIn: bounds.insetBy(dx: 0.75, dy: 0.75)).cgPath
        ring.strokeStart = 0
        ring.strokeEnd = 1
        ring.removeAllAnimations()
        ring.fillColor = nil
        glyph.isHidden = true
        bang.isHidden = true
        bar.isHidden = true
        switch status {
        case .done:
            ring.path = UIBezierPath(ovalIn: bounds).cgPath
            ring.fillColor = cg(Quiet.ink2UI)
            ring.strokeColor = nil
            glyph.isHidden = false
            glyph.image = UIImage(
                systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: size * 0.5, weight: .bold))?
                .withTintColor(Quiet.paperUI.resolvedColor(with: traits), renderingMode: .alwaysOriginal)
            glyph.frame = bounds
        case .current:
            // `Spinner`: an arc in the live color, turning.
            ring.strokeColor = cg(Quiet.liveUI)
            ring.strokeStart = 0.12
            ring.strokeEnd = 0.82
            let turn = CABasicAnimation(keyPath: "transform.rotation.z")
            turn.fromValue = 0
            turn.toValue = Double.pi * 2
            turn.duration = UIAccessibility.isReduceMotionEnabled ? 2.4 : 0.9
            turn.repeatCount = .infinity
            turn.isRemovedOnCompletion = false
            ring.add(turn, forKey: "turn")
        case .pending:
            ring.strokeColor = cg(Quiet.rule2UI)
        case .blocked:
            ring.strokeColor = cg(Quiet.alarmUI)
            bang.isHidden = false
            bang.font = .systemFont(ofSize: size * 0.6, weight: .bold)
            bang.textColor = Quiet.alarmUI
            bang.frame = bounds
        case .abandoned:
            ring.strokeColor = cg(Quiet.mutedUI)
            bar.isHidden = false
            bar.backgroundColor = Quiet.mutedUI
            bar.frame = CGRect(x: (size - size * 0.4) / 2, y: (size - 1.5) / 2, width: size * 0.4, height: 1.5)
        }
    }
}

private extension UIColor {
    /// The color as a key, for content drawn in it.
    var hexKey: String {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        getRed(&r, green: &g, blue: &b, alpha: &a)
        return "\(Int(r * 255))-\(Int(g * 255))-\(Int(b * 255))"
    }
}
