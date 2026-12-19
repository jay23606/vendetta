import SwiftUI
import VendettaKit

/// How much of a chat shows, on this device: only what the owner and the
/// agent said to each other, the chat as settings leave it, or every call and
/// thought as well.
enum ChatViewMode: String, CaseIterable, Identifiable {
    case reply, normal, all

    static let key = "chatViewMode"

    /// The kit's mode of the same name, by a plain switch: nothing crosses the FFI while a view draws.
    var kit: ViewMode {
        switch self {
        case .reply: .reply
        case .normal: .normal
        case .all: .all
        }
    }
    var id: String { rawValue }

    var label: String {
        switch self {
        case .reply: "Reply"
        case .normal: "Normal"
        case .all: "All"
        }
    }

    var symbol: String {
        switch self {
        case .reply: "text.bubble"
        case .normal: "text.alignleft"
        case .all: "list.bullet.indent"
        }
    }

    var detail: String {
        switch self {
        case .reply: "Prompts, final replies, questions, approvals"
        case .normal: "Runs fold into one line"
        case .all: "Every tool call and thought"
        }
    }

    /// A setting's value in this mode: Reply and All fix it, Normal keeps the owner's.
    func resolves(_ setting: Bool, reply: Bool, all: Bool) -> Bool {
        switch self {
        case .reply: reply
        case .normal: setting
        case .all: all
        }
    }
}

/// The chat's title as a menu: the view mode, then Changes, Team and Usage.
struct ChatTitleMenu<Title: View>: View {
    @Environment(AppModel.self) private var model
    let topic: String?
    @Binding var mode: String
    @Binding var changes: Bool
    @Binding var inspecting: Bool
    @Binding var choosingTeam: Bool
    @ViewBuilder var title: Title

    var body: some View {
        let info = model.feed(topic).topic
        Menu {
            Picker("View", selection: $mode) {
                ForEach(ChatViewMode.allCases) { mode in
                    Label(mode.label, systemImage: mode.symbol).tag(mode.rawValue)
                }
            }
            .pickerStyle(.inline)
            if topic != nil {
                Section {
                    Button { changes = true } label: { Label("Changes", systemImage: "plusminus") }
                        .accessibilityIdentifier("chat-changes")
                    if info?.manager == true {
                        Button { choosingTeam = true } label: { Label("Team", systemImage: "person.2") }
                            .accessibilityIdentifier("chat-team")
                    }
                    Button { inspecting = true } label: { Label("Usage", systemImage: "gauge.with.dots.needle.33percent") }
                        .accessibilityIdentifier("chat-usage")
                }
            }
        } label: {
            title
        }
        .buttonStyle(.plain)
        .foregroundStyle(Quiet.ink)
        .accessibilityIdentifier("chat-title-menu")
    }
}
