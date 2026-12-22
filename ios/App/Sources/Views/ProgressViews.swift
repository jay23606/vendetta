import SwiftUI
import UIKit
import VendettaKit

/// A Progress item the owner replies to: the composer quotes it as it quotes
/// a message, and the send carries `progress_item {plan, item}`.
struct ProgressReply: Equatable, Hashable {
    var plan: String
    var item: String
    var text: String
}

private struct ProgressReplyKey: EnvironmentKey {
    static let defaultValue: (@MainActor (ProgressReply) -> Void)? = nil
}

extension EnvironmentValues {
    /// Quotes a Progress item in the chat's composer; nil where nothing replies.
    var replyToProgressItem: (@MainActor (ProgressReply) -> Void)? {
        get { self[ProgressReplyKey.self] }
        set { self[ProgressReplyKey.self] = newValue }
    }
}

extension WireProgress {
    /// Its item with that ID, in any phase.
    func item(_ id: String) -> WireProgressItem? {
        for phase in phases {
            if let item = phase.items.first(where: { $0.id == id }) { return item }
        }
        return nil
    }
}

extension WirePlanStatus {
    /// How VoiceOver names it.
    var spoken: String {
        switch self {
        case .done: "Done"
        case .active: "In progress"
        case .pending: "Pending"
        case .blocked: "Blocked"
        case .abandoned: "Abandoned"
        }
    }
}

// MARK: - Items

/// A plan's items by phase, joined by a hairline: each with its mark, its
/// text, who does it, the change holding its work, and a reply button.
struct ProgressList: View {
    var progress: WireProgress
    /// Whether an item still takes a reply: a card's items gone from the
    /// current plan show none.
    var replies: (WireProgressItem) -> Bool = { _ in true }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(progress.phases.enumerated()), id: \.offset) { _, phase in
                VStack(alignment: .leading, spacing: 4) {
                    // One phase needs no heading; several are named.
                    if progress.phases.count > 1, !phase.name.isEmpty {
                        Text(phase.name).font(Quiet.Fonts.section).foregroundStyle(Quiet.muted)
                            .padding(.bottom, 2)
                    }
                    ForEach(Array(phase.items.enumerated()), id: \.element.id) { index, item in
                        ProgressItemRow(
                            plan: progress.id, item: item, last: index == phase.items.count - 1, replies: replies(item))
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// One Progress item: its mark on the timeline, its text, and under it who
/// does it and the change holding its work; the reply button on the right.
struct ProgressItemRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openReference) private var openReference
    @Environment(\.openPluginPage) private var openPluginPage
    @Environment(\.replyToProgressItem) private var replyToItem
    var plan: String
    var item: WireProgressItem
    var last = false
    var replies = true
    /// A step's reply button: level with its text's first line, 44 points to press and clear of the next step's, 4 below.
    static var reach: (line: CGFloat, row: CGFloat, above: CGFloat, below: CGFloat) { reach(line: UIFont.second().lineHeight.rounded(.up)) }

    static func reach(line: CGFloat) -> (line: CGFloat, row: CGFloat, above: CGFloat, below: CGFloat) {
        (line, max(40, line + 13), 13, max(31 - line, 4))
    }
    @ScaledMetric(relativeTo: .subheadline) private var marker = Quiet.Metrics.stepMarker

    var body: some View {
        let reach = Self.reach
        HStack(alignment: .top, spacing: 10) {
            StepMarker(status: QuietStep.Status(item.status))
                .frame(width: marker, height: marker)
                .padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                Text(item.text)
                    .secondFont()
                    .foregroundStyle(ink)
                    .strikethrough(item.status == .abandoned, color: Quiet.muted)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityLabel("\(item.text), \(item.status.spoken)")
                if item.link != nil || item.change != nil {
                    HStack(spacing: 12) {
                        if let link = item.link, let reference = Reference.of(link: link.link) {
                            Button {
                                Haptics.select()
                                if let openReference { openReference(reference, [link]) } else {
                                    Task { await model.openReference(reference, refs: [link]) }
                                }
                            } label: {
                                Label(linkLabel(link), systemImage: reference.anchor == nil ? "bubble.left" : "arrowshape.turn.up.left")
                                    .lineLimit(1)
                            }
                            .accessibilityIdentifier("progress-link-\(item.id)")
                        }
                        if let change = item.change, let url = URL(string: change), let page = PageMarks.link(url) {
                            Button {
                                Haptics.select()
                                if let openPluginPage { openPluginPage(page.plugin, page.page) } else {
                                    model.push(.plugin(plugin: page.plugin, page: page.page))
                                }
                            } label: {
                                Label("Changes", systemImage: "plus.forwardslash.minus")
                            }
                            .accessibilityIdentifier("progress-change-\(item.id)")
                        }
                    }
                    .labelStyle(ProgressLinkLabel())
                    .buttonStyle(.plain)
                }
            }
            .padding(.bottom, last ? 0 : 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            if replies, let replyToItem {
                Button {
                    Haptics.select()
                    replyToItem(ProgressReply(plan: plan, item: item.id, text: item.text))
                } label: {
                    Image(systemName: "arrowshape.turn.up.left")
                        .font(.footnote)
                        .foregroundStyle(Quiet.muted)
                        .frame(width: 32, height: reach.line)
                        .tapArea(above: reach.above, below: reach.below, sides: 6)
                }
                .buttonStyle(.plain)
                // The next step's is as far below as a finger needs.
                .padding(.bottom, last ? 0 : reach.row - reach.line)
                .accessibilityLabel("Reply to \(item.text)")
                .accessibilityIdentifier("progress-reply-\(item.id)")
            }
        }
        .overlay(alignment: .topLeading) {
            if !last {
                Rectangle()
                    .fill(Quiet.rule2)
                    .frame(width: 1)
                    .padding(.top, marker + 5)
                    .padding(.bottom, 1)
                    .padding(.leading, marker / 2 - 0.5)
            }
        }
    }

    private var ink: Color {
        switch item.status {
        case .done, .abandoned: Quiet.muted
        case .active: Quiet.ink
        case .blocked: Quiet.alarmInk
        case .pending: Quiet.ink2
        }
    }

    /// The chat doing it, by its name here; a reply in it says so.
    private func linkLabel(_ link: WireRef) -> String {
        let chat = link.topic.map { model.listing.displayName($0) } ?? "Agent"
        return link.anchor == nil ? chat : "Reply in \(chat)"
    }
}

/// An item's link: a small icon and its words, muted.
private struct ProgressLinkLabel: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 4) {
            configuration.icon.font(.caption2)
            configuration.title.font(.footnote)
        }
        .foregroundStyle(Quiet.muted)
        .frame(minHeight: 24)
        .tapArea(above: 10, below: 10, sides: 6)
    }
}

// MARK: - In the chat

/// The plan as it was made, posted once in the chat: `Progress 0/5` and its
/// items. Items still in the current plan take a reply.
struct ProgressCard: View {
    @Environment(AppModel.self) private var model
    var message: Message
    var progress: WireProgress

    var body: some View {
        let current = model.feed(message.topic).progress
        VStack(alignment: .leading, spacing: 10) {
            ProgressHeading(done: progress.summary.done, total: progress.summary.total)
            ProgressList(progress: progress) { item in
                current?.id == progress.id && current?.item(item.id) != nil
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 12)
        .frame(maxWidth: 680, alignment: .leading)
        .chatCard()
        .accessibilityIdentifier("progress-card")
    }
}

/// One change of the plan, as a line in the chat: the counts after it, then
/// each item it changed with its mark.
struct ProgressUpdateLine: View {
    var update: WireProgressUpdate

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ProgressHeading(done: update.done, total: update.total)
            ForEach(Array(update.changes.enumerated()), id: \.offset) { _, change in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    ProgressChangeMark(kind: change.kind)
                    Text(change.item.text)
                        .secondFont()
                        .foregroundStyle(change.kind == .removed || change.kind == .abandoned ? Quiet.muted : Quiet.ink2)
                        .strikethrough(change.kind == .removed || change.kind == .abandoned, color: Quiet.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
            }
        }
        .accessibilityIdentifier("progress-update")
    }
}

/// `Progress 3/7`: the word, then the count.
struct ProgressHeading: View {
    var done: UInt32
    var total: UInt32

    var body: some View {
        HStack(spacing: 6) {
            Text("Progress").font(Quiet.Fonts.kicker)
            Text("\(done)/\(total)").font(Quiet.Fonts.time).monospacedDigit()
        }
        .foregroundStyle(Quiet.muted)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Progress \(done) of \(total)")
    }
}

/// What a change did to its item: added, removed, or the status it took.
struct ProgressChangeMark: View {
    var kind: WireProgressChangeKind
    static let column: CGFloat = 14
    @ScaledMetric(relativeTo: .caption) private var width = ProgressChangeMark.column

    var body: some View {
        Group {
            switch kind {
            case .added: Image(systemName: "plus").foregroundStyle(Quiet.ink2)
            case .removed: Image(systemName: "minus").foregroundStyle(Quiet.muted)
            case .done: Image(systemName: "checkmark").foregroundStyle(Quiet.live)
            case .started: Image(systemName: "play.fill").foregroundStyle(Quiet.live)
            case .pending: Image(systemName: "circle").foregroundStyle(Quiet.muted)
            case .blocked: Image(systemName: "exclamationmark.triangle").foregroundStyle(Quiet.alarm)
            case .abandoned: Image(systemName: "slash.circle").foregroundStyle(Quiet.muted)
            }
        }
        .font(.caption.weight(.semibold))
        .frame(width: width)
        .accessibilityLabel(spoken)
    }

    private var spoken: String {
        switch kind {
        case .added: "Added"
        case .removed: "Removed"
        case .done: "Done"
        case .started: "Started"
        case .pending: "Back to pending"
        case .blocked: "Blocked"
        case .abandoned: "Abandoned"
        }
    }
}

/// The Progress item an owner's message replied to, as a replied-to quote.
struct ProgressItemQuote: View {
    var text: String

    var body: some View {
        HStack(spacing: 6) {
            Rectangle().fill(Quiet.rule2).frame(width: 1)
            VStack(alignment: .leading, spacing: 1) {
                Text("Progress").font(Quiet.Fonts.kicker).foregroundStyle(Quiet.muted)
                Text(text).font(.footnote).foregroundStyle(Quiet.ink2).lineLimit(2)
            }
        }
        .padding(.horizontal, 2)
        .padding(.vertical, 2)
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("progress-quote")
    }
}

// MARK: Subagents

extension Subagent.Status {
    /// The state icon it wears, as an agent of its own would.
    var state: AgentState {
        switch self {
        case .pending: .starting
        case .running: .running
        case .waiting: .question
        }
    }
}

extension Subagent {
    /// Its type and model, under its task.
    var about: String? {
        let parts = [kind, model].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}

struct SubagentRef: Identifiable {
    let id: String
}

/// One subagent: its state, its task, and how long it has run; below, its type, model, and the call
/// it is in.
struct SubagentRow: View {
    let subagent: Subagent

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            StateGlyph(state: subagent.status.state, size: 16).accessibilityLabel(subagent.status.label).padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(subagent.description).secondFont().foregroundStyle(Quiet.ink).lineLimit(1)
                    Spacer(minLength: 4)
                    if let started = subagent.started { RunningTime(since: started) }
                }
                if let about = subagent.about { Text(about).font(.footnote).foregroundStyle(Quiet.ink2).lineLimit(1) }
                if let call = subagent.currentTool {
                    ToolCallLine(name: call.name, detail: call.detail)
                } else if subagent.status != .running {
                    Text(subagent.status.label).font(.footnote).foregroundStyle(Quiet.toneInk(subagent.status.state))
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("subagent-\(subagent.id)")
    }
}

/// How long something has run, moving with the clock.
struct RunningTime: View {
    let since: Date

    var body: some View {
        TimelineView(RunningSchedule(since: since)) { context in
            Text(Elapsed.text(max(0, context.date.timeIntervalSince(since) + RunningSchedule.slack)))
        }
        .font(Quiet.Fonts.time).monospacedDigit().foregroundStyle(Quiet.muted)
        .fixedSize()
    }
}

/// The moments its words change: each second of its first minute, then as each minute is full.
struct RunningSchedule: TimelineSchedule {
    let since: Date

    func entries(from start: Date, mode: TimelineScheduleMode) -> AnySequence<Date> {
        AnySequence {
            var next: Date? = start
            return AnyIterator {
                defer { next = next.map(after) }
                return next
            }
        }
    }

    /// A moment worked out from `since` reads back a hair short of it.
    static let slack: TimeInterval = 0.001

    func after(_ date: Date) -> Date {
        let run = date.timeIntervalSince(since) + Self.slack
        let step: TimeInterval = run < 60 ? 1 : 60
        return since.addingTimeInterval(((run / step).rounded(.down) + 1) * step)
    }
}

/// What one subagent is doing, live, in its own sheet.
struct SubagentSheet: View {
    let feed: ChatFeed
    let id: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            SubagentDetail(feed: feed, id: id)
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
                }
        }
        .presentationDetents([.medium, .large])
    }
}

/// A subagent's task, type, model, state, time, and calls; once it is no
/// longer listed, says it finished.
struct SubagentDetail: View {
    let feed: ChatFeed
    let id: String

    var body: some View {
        let subagent = feed.subagents.first { $0.id == id }
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if let subagent {
                    Text(subagent.description).font(Quiet.Fonts.title).foregroundStyle(Quiet.ink)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("subagent-title")
                    if subagent.activity != nil || !subagent.tools.isEmpty {
                        VStack(alignment: .leading, spacing: 8) {
                            Text("Doing now").font(Quiet.Fonts.section).foregroundStyle(Quiet.ink)
                            if let activity = subagent.activity {
                                Text(activity).secondFont().foregroundStyle(Quiet.ink2)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            ForEach(Array(subagent.tools.enumerated()), id: \.offset) { _, call in
                                CurrentToolLine(call: call, others: 0)
                                    .opacity(call.done ? 0.6 : 1)
                            }
                        }
                        .accessibilityIdentifier("subagent-doing")
                    }
                    VStack(spacing: 0) {
                        if let kind = subagent.kind { field("Type", kind) }
                        if let name = subagent.name { field("Name", name) }
                        if let model = subagent.model { field("Model", model) }
                        HStack {
                            Text("Status").secondFont().foregroundStyle(Quiet.muted)
                            Spacer()
                            StateGlyph(state: subagent.status.state, size: 14).accessibilityHidden(true)
                            Text(subagent.status.label).secondFont().foregroundStyle(Quiet.ink)
                        }
                        .padding(.vertical, 10)
                        if let started = subagent.started {
                            Hairline()
                            HStack {
                                Text("Running for").secondFont().foregroundStyle(Quiet.muted)
                                Spacer()
                                RunningTime(since: started)
                            }
                            .padding(.vertical, 10)
                            field("Started", started.formatted(date: .omitted, time: .standard))
                        }
                    }
                } else {
                    Text("This subagent finished.").secondFont().foregroundStyle(Quiet.muted)
                        .accessibilityIdentifier("subagent-finished")
                }
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Quiet.paper)
        .navigationTitle("Subagent")
        .navigationBarTitleDisplayMode(.inline)
    }

    @ViewBuilder
    private func field(_ label: String, _ value: String) -> some View {
        VStack(spacing: 0) {
            HStack(alignment: .firstTextBaseline) {
                Text(label).secondFont().foregroundStyle(Quiet.muted)
                Spacer(minLength: 12)
                Text(value).secondFont().monospacedDigit().foregroundStyle(Quiet.ink)
                    .lineLimit(1).truncationMode(.middle)
            }
            .padding(.vertical, 10)
            Hairline()
        }
    }
}
