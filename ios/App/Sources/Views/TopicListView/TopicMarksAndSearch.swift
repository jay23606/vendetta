import SwiftUI
import VendettaKit

/// What a project's vendetta.toml needs from the owner, beside its name:
/// tinted words, in the alarm tone when the file doesn't check.
struct FileNeedTag: View {
    var need: FileNeed

    var body: some View {
        // The colour goes on the words alone: the ask tone, or alarm when the file doesn't check.
        Text(need.tag)
            .font(Quiet.Fonts.chip)
            .foregroundStyle(need == .invalid ? Quiet.alarm : Quiet.ask)
            .lineLimit(1)
            .fixedSize()
            .layoutPriority(2)
            .accessibilityLabel(need.spoken)
            .accessibilityIdentifier("file-need")
    }
}

/// How a sandbox project with no agents yet is, beside its name: its
/// sandbox being made, failed, or as it runs.
struct ProjectStatusTag: View {
    var status: ProjectStatus

    var body: some View {
        HStack(spacing: 3) {
            Image(systemName: "shippingbox")
            Text(status.label)
        }
        .font(Quiet.Fonts.chip)
        .foregroundStyle(status == .unreachable || status == .unavailable ? Quiet.alarm : Quiet.muted)
        .lineLimit(1)
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Sandbox \(status.label)")
        .accessibilityIdentifier("project-status")
    }
}

/// The mark of a kept conversation, which auto-delete never removes: a
/// bookmark, as the pin already means pinned to the top of the list.
/// A pinned chat's pin before its name, as a pinned project's header draws it.
struct PinnedMark: View {
    var body: some View {
        Image(systemName: "pin.fill").font(.caption2).foregroundStyle(Quiet.faint)
            .accessibilityLabel("Pinned")
    }
}

struct KeptMark: View {
    var kept: Bool
    /// An ephemeral chat shows a timer instead: it goes once idle.
    var ephemeral = false
    var size: CGFloat? = nil

    var body: some View {
        if ephemeral && !kept {
            Image(systemName: "flame")
                .font(size.map { .system(size: $0, weight: .semibold) } ?? .caption)
                .foregroundStyle(.secondary)
                .accessibilityLabel("Ephemeral")
                .accessibilityIdentifier("ephemeral-mark")
        } else if kept {
            Image(systemName: "bookmark.fill")
                .font(size.map { .system(size: $0, weight: .semibold) } ?? .caption)
                .foregroundStyle(.secondary)
                .accessibilityLabel("Kept")
                .accessibilityIdentifier("kept-mark")
        }
    }
}

/// The sandbox an agent runs in: a shipping box and its name, dimmed with its
/// state when the sandbox is not running. Nothing for the host's own agents.
struct SandboxMark: View {
    @Environment(AppModel.self) private var model
    var sandbox: WireAgentSandbox?
    var size: CGFloat? = nil
    /// Where a header shows the name and the state apart, each says one.
    var name = true
    var state = true

    var body: some View {
        if let sandbox {
            let dimmed = sandbox.dimmed
            HStack(spacing: 2) {
                Image(systemName: dimmed ? "shippingbox" : "shippingbox.fill")
                if name { Text(sandbox.name).lineLimit(1) }
                // The name gives way first: the state always shows.
                if state, let label = sandbox.stateLabel { Text(name ? "· \(label)" : label).lineLimit(1).fixedSize() }
            }
            .font(size.map { .system(size: $0, weight: .semibold) } ?? .caption)
            .foregroundStyle(.secondary)
            .opacity(dimmed ? 0.7 : 1)
            // The title keeps its room first.
            .layoutPriority(-1)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(sandbox.accessibilityLabel)
            .accessibilityIdentifier("sandbox-mark")
        }
    }
}

/// A worker's icon, as the kit names it (`workerIcon`): a built-in one as its symbol, or
/// the owner's emoji.
struct WorkerGlyph: View {
    var icon: String
    var size: CGFloat = 12

    /// The SF Symbol of a built-in icon; nil for an emoji.
    static func symbol(_ icon: String) -> String? {
        switch icon {
        case "linux": "terminal"
        case "apple": "apple.logo"
        case "desktop": "desktopcomputer"
        case "laptop": "laptopcomputer"
        case "server": "server.rack"
        case "raspberry-pi": "cpu"
        case "cloud": "cloud"
        default: nil
        }
    }

    /// A built-in icon's name in words.
    static func title(_ icon: String) -> String {
        switch icon {
        case "linux": "Linux"
        case "apple": "Apple"
        case "desktop": "Desktop"
        case "laptop": "Laptop"
        case "server": "Server"
        case "raspberry-pi": "Raspberry Pi"
        case "cloud": "Cloud"
        default: icon
        }
    }

    var body: some View {
        if let symbol = Self.symbol(icon) {
            Image(systemName: symbol).font(.system(size: size, weight: .regular))
        } else {
            Text(icon).font(.system(size: size))
        }
    }
}

/// When auto-delete removes a stopped conversation, such as "Deletes in 2d",
/// counting down each minute; nothing for one it leaves alone.
struct DeletesIn: View {
    @Environment(AppModel.self) private var model
    var deletesMs: Int64?
    var font: Font = .caption

    var body: some View {
        if let deletesMs {
            TimelineView(.everyMinute) { context in
                if let text = VendettaKit.deletesIn(deletesMs, now: context.date) {
                    Text(text)
                        .font(font.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .fixedSize()
                        .accessibilityLabel("\(text). Keep it to stop that.")
                        .accessibilityIdentifier("deletes-in")
                }
            }
        }
    }
}

/// How long an agent's status has gone unreported, such as "Status stale for
/// 3h", counting up each minute; nothing while it is reported.
struct StaleFor: View {
    var staleMs: Int64?
    var font: Font = .caption

    var body: some View {
        if let staleMs {
            TimelineView(.everyMinute) { context in
                if let text = VendettaKit.staleFor(staleMs, now: context.date) {
                    Text(text)
                        .font(font.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .fixedSize()
                        .accessibilityIdentifier("stale-for")
                }
            }
        }
    }
}

/// The mark of a muted agent, whose chat notifies no one but for its alerts.
struct MutedMark: View {
    var topic: Topic
    var size: CGFloat? = nil

    var body: some View {
        if topic.muted {
            Image(systemName: "bell.slash.fill")
                .font(size.map { .system(size: $0, weight: .semibold) } ?? .caption)
                .foregroundStyle(.secondary)
                .accessibilityLabel("Muted")
                .accessibilityIdentifier("muted-\(topic.id)")
        }
    }
}

/// The mark of an agent whose session reloads for new tools the admin shared
/// once it is idle: a small glyph beside the muted and kept ones, never its
/// state.
struct ReloadMark: View {
    @Environment(AppModel.self) private var model
    var topic: Topic
    var size: CGFloat? = nil

    var body: some View {
        if topic.reloadPending {
            HStack(spacing: 2) {
                Image(systemName: "wrench.and.screwdriver.fill")
            }
            .font(size.map { .system(size: $0, weight: .semibold) } ?? .caption)
            .foregroundStyle(.secondary)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Updating tools when idle")
            .accessibilityIdentifier("reload-\(topic.id)")
        }
    }
}

extension AgentState {
    /// The web client's and the terminal chooser's colour for the state (`Quiet.tone`).
    @MainActor var color: Color { tone }
}

/// What the home screen's message search runs for.
struct MessageSearch: Equatable {
    var query: String
    var scope: SearchScope
}

extension SearchScope {
    /// The search field's placeholder.
    var prompt: String {
        switch self {
        case .titles: "Chats and projects"
        case .messages: "Messages"
        case .all: "Chats and messages"
        }
    }
}

struct SearchHitRow: View {
    @Environment(AppModel.self) private var model
    var hit: SearchHit
    var query: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(model.listing.displayName(hit.topic)).font(.caption.weight(.semibold)).lineLimit(1)
                Spacer()
                Text(hit.message.date, style: .date).font(.caption2).foregroundStyle(.secondary)
            }
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                TeamTagMark(topic: hit.topic.flatMap { model.listing.topics[$0] }, size: 10, followed: true, opens: false)
                Text(highlighted).font(.subheadline).lineLimit(3)
            }
        }
    }

    var highlighted: AttributedString {
        let text = hit.snippet
        var value = AttributedString(text)
        if let range = text.range(of: query, options: [.caseInsensitive, .diacriticInsensitive]),
            let start = AttributedString.Index(range.lowerBound, within: value),
            let end = AttributedString.Index(range.upperBound, within: value)
        {
            value[start..<end].backgroundColor = .yellow.opacity(0.4)
            value[start..<end].font = .subheadline.bold()
        }
        return value
    }
}

/// Where an agent runs, quietly: its worker's icon, with a box and its sandbox's name in one, as
/// a row shows it before its folder and a header below its name. A worker the workers list
/// lacks is named instead (`arch`, `arch/home`) after a rack or a box. The worker's name is
/// VoiceOver's.
struct PlaceMark: View {
    var place: AgentPlace
    /// Before a folder on the same line: a separator follows.
    var separated = false
    /// A named worker's rack; a sandbox's box always shows.
    var symbol = true
    var ink = Quiet.faint

    var body: some View {
        HStack(spacing: 2) {
            if let icon = place.icon {
                WorkerGlyph(icon: icon, size: separated ? 11 : 12)
                if let sandbox = place.sandboxName {
                    Image(systemName: "shippingbox").padding(.leading, 2)
                    Text(sandbox).lineLimit(1)
                }
            } else {
                if symbol || place.sandbox { Image(systemName: place.symbol) }
                Text(place.short).lineLimit(1)
            }
            if separated { Text("·").padding(.leading, 2) }
        }
        .font(separated ? Quiet.Fonts.meta : .caption)
        .foregroundStyle(ink)
        // Before a folder it stays whole; beside a name, the name keeps its room first.
        .fixedSize(horizontal: separated, vertical: false)
        .layoutPriority(separated ? 0 : -1)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("On \(place.full)")
        .accessibilityIdentifier("place-\(place.short)")
    }
}


// MARK: Shared marks

/// Another person shares this chat or project: two people and their name,
/// dimmed while their Vendetta is not reachable.
struct SharedMark: View {
    var shared: WireSharedFrom?
    /// Without the name, where a row's project header already says it.
    var name = true

    var body: some View {
        if let shared {
            HStack(spacing: 3) {
                Image(systemName: "person.2.fill").imageScale(.small)
                if name { Text(shared.by).lineLimit(1) }
            }
            .font(.caption2.weight(.medium))
            .foregroundStyle(.secondary)
            .opacity(shared.state == .linked ? 1 : 0.55)
            .fixedSize()
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(shared.accessibilityLabel)
            .accessibilityIdentifier("shared-mark")
        }
    }
}

/// In place of the composer, for a chat this person cannot prompt.
struct SharedComposerNote: View {
    var note: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "eye")
            Text(note).fixedSize(horizontal: false, vertical: true)
        }
        .font(.footnote)
        .foregroundStyle(.secondary)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(.bar)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("shared-composer-note")
    }
}

/// A project another person shares: who shares it, dimmed while their Vendetta is out of reach.
struct GroupMark: View {
    @Environment(AppModel.self) private var model
    /// The project's group, its section's id.
    var group: String

    var body: some View {
        if let shared = model.listing.groups[group]?.shared {
            SharedMark(shared: shared)
        }
    }
}
