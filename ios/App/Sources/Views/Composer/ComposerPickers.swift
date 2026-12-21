import SwiftUI
import UIKit
import VendettaKit

/// Where the chat puts what a list above the message box must fit between.
struct PickerBounds: Equatable {
    /// The bottom of the chat's header, its bars under the title included.
    var header: CGFloat
    /// The top of the bars above the message box.
    var bars: CGFloat
}

private struct PickerBoundsKey: EnvironmentKey {
    static let defaultValue: PickerBounds? = nil
}

extension EnvironmentValues {
    /// The open chat's; nil outside one.
    var pickerBounds: PickerBounds? {
        get { self[PickerBoundsKey.self] }
        set { self[PickerBoundsKey.self] = newValue }
    }
}

/// Holds a list above the message box to the room there is: `most` tall, less
/// when the keyboard and the chat's bars leave less, so its first rows and the
/// bars over it never go beneath the header.
struct PickerRoom: ViewModifier {
    @Environment(\.pickerBounds) private var bounds
    var most: CGFloat
    @State private var frame: CGRect?

    /// Two rows, however little room there is.
    static let least: CGFloat = 88

    func body(content: Content) -> some View {
        content
            .frame(maxHeight: Self.height(most: most, frame: frame, bounds: bounds))
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { frame = $0 }
    }

    /// The list's bottom stands on the message box and the bars keep their height above
    /// it, so what it gets is the same whatever height it has now.
    static func height(most: CGFloat, frame: CGRect?, bounds: PickerBounds?) -> CGFloat {
        guard let frame, let bounds, bounds.bars.isFinite else { return most }
        let bars = max(0, frame.minY - bounds.bars)
        return min(most, max(least, frame.maxY - bounds.header - bars))
    }
}

/// Agents and tasks matching the @ word being typed, the chat's project's agents first.
struct MentionPicker: View {
    @Environment(AppModel.self) private var model
    /// The chat it is typed in: a shared one lists its people first.
    var topic: String? = nil
    var term: String
    /// The message's photos, listed first.
    var photos: [(number: Int, preview: UIImage?)] = []
    var pick: (Mention) -> Void

    var body: some View {
        let pictures = photos.filter { Mention.photo($0.number).matches(term) }
        let matches = model.mentionChoices(topic: topic, term: term)
        Group {
            if matches.isEmpty && pictures.isEmpty {
                Text(term.isEmpty ? "No one to mention" : "Nothing matches “\(term)”")
                    .font(.footnote).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, minHeight: 44)
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(pictures, id: \.number) { photo in
                            let mention = Mention.photo(photo.number)
                            Button { pick(mention) } label: {
                                HStack(spacing: 10) {
                                    Group {
                                        if let preview = photo.preview {
                                            Image(uiImage: preview).resizable().scaledToFill()
                                        } else {
                                            Image(systemName: "photo").foregroundStyle(.tint)
                                        }
                                    }
                                    .frame(width: 28, height: 28)
                                    .clipShape(RoundedRectangle(cornerRadius: 4))
                                    Text(mention.name).font(.subheadline.weight(.medium)).lineLimit(1)
                                    Spacer(minLength: 0)
                                }
                                .padding(.horizontal, 12)
                                .frame(minHeight: 44)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(mention.name)
                            .accessibilityHint("Names this attached photo for the agent")
                            .accessibilityIdentifier("mention-photo-\(photo.number)")
                        }
                        ForEach(matches, id: \.kindAndId) { mention in
                            Button { pick(mention) } label: {
                                HStack(spacing: 10) {
                                    Image(systemName: mention.symbol)
                                        .foregroundStyle(mention.kind == .person ? AnyShapeStyle(Quiet.ink2) : AnyShapeStyle(.tint))
                                        .frame(width: 24)
                                    VStack(alignment: .leading, spacing: 1) {
                                        Text(mention.name).font(.subheadline.weight(.medium)).lineLimit(1)
                                        if !mention.detail.isEmpty {
                                            Text(mention.detail).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                                        }
                                    }
                                    Spacer(minLength: 0)
                                }
                                .padding(.horizontal, 14)
                                .frame(minHeight: 44)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityHint(mention.hint)
                            .accessibilityIdentifier("mention-\(mention.kind.rawValue)-\(mention.id)")
                        }
                    }
                }
                // Another word's list opens at its first match, wherever this one was scrolled.
                .id(term)
                .modifier(PickerRoom(most: 220))
            }
        }
        .background(.bar)
        .task {
            // Chats' conversation keys come from history; tasks from the hub.
            if model.history.isEmpty { await model.refreshHistory() }
            if model.tasks == nil && model.state.personalHub { model.refreshTasks() }
        }
        .accessibilityIdentifier("mention-picker")
    }
}

extension Mention {
    var kindAndId: String { "\(kind.rawValue):\(id)" }

    var symbol: String {
        switch kind {
        case .person: "person.fill"
        case .agent: "person.crop.circle"
        case .task: "checklist"
        case .photo: "photo"
        }
    }

    var hint: String {
        switch kind {
        case .person: "Writes a note to this person; the agent won't see it"
        case .agent: "Mentions this agent"
        case .task: "Mentions this task"
        case .photo: "Names this attached photo for the agent"
        }
    }
}

/// Under the composer while the draft names a person: only people see it,
/// and why it cannot go yet when it carries what a note does not.
struct NoteWarning: View {
    var blocked: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Label(Mention.noteWarning, systemImage: "person.2")
                .accessibilityIdentifier("note-warning")
            if let blocked {
                Text(blocked)
                    .foregroundStyle(Quiet.ink2)
                    .accessibilityIdentifier("note-blocked")
            }
        }
        .font(Quiet.Fonts.meta)
        .foregroundStyle(Quiet.muted)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, Quiet.Metrics.gutter)
        .padding(.top, 8)
        .accessibilityElement(children: .combine)
    }
}

/// An attached photo open in the editor, by its place among the attachments.
struct EditingPhoto: Identifiable {
    var index: Int
    var id: Int { index }
}

extension View {
    /// Opens the attached photo `editing` names in the photo editor; Done puts
    /// the edited photo in its place, so `@Photo` references to it stay.
    func editsPhotos(_ attachments: Binding<[OutgoingAttachment]>, editing: Binding<EditingPhoto?>) -> some View {
        modifier(PhotoEditing(attachments: attachments, editing: editing))
    }
}

private struct PhotoEditing: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var attachments: [OutgoingAttachment]
    @Binding var editing: EditingPhoto?

    func body(content: Content) -> some View {
        content.fullScreenCover(item: $editing) { editing in
            if attachments.indices.contains(editing.index), let image = UIImage(data: attachments[editing.index].data) {
                PhotoEditor(image: image) { edited in replace(editing.index, with: edited) }
                    .environment(model)
            }
        }
    }

    private func replace(_ index: Int, with image: UIImage) {
        guard attachments.indices.contains(index), attachments[index].kind == .photo else { return }
        do {
            attachments[index] = try PhotoPreparation.jpeg(from: image)
        } catch {
            model.toast = .init(text: error.localizedDescription, isError: true)
        }
    }
}

/// The slash commands the chat's agent runs, as their name is typed after a
/// `/`; picking one fills it in, ready for what it takes.
struct CommandPicker: View {
    @Environment(AppModel.self) private var model
    var topic: String
    var query: String
    var pick: (SlashCommand) -> Void

    /// Loading, or with something matching; nothing shows after a failure.
    static func shows(_ commands: AppModel.SlashCommands?, _ query: String) -> Bool {
        switch commands {
        case nil, .loading: true
        case .loaded(let all, _): !SlashCommand.matching(query, in: all).isEmpty
        case .failed: false
        }
    }

    var body: some View {
        Group {
            if case .loaded(let all, _) = model.slashCommands(topic: topic) {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(SlashCommand.matching(query, in: all)) { command in
                            Button { pick(command) } label: { row(command) }
                                .buttonStyle(.plain)
                                .accessibilityLabel([command.name, command.hint, command.description].compactMap { $0 }
                                    .filter { !$0.isEmpty }.joined(separator: ", "))
                                .accessibilityHint("Fills in this command")
                        }
                    }
                }
                .modifier(PickerRoom(most: 250))
            } else {
                HStack(spacing: 8) {
                    ProgressView()
                    Text("Loading commands…").font(.footnote).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, minHeight: 44)
            }
        }
        .background(.bar)
        .task(id: topic) { model.loadSlashCommands(topic: topic) }
        .accessibilityIdentifier("command-picker")
    }

    private func row(_ command: SlashCommand) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                // One line that takes what the badge leaves; a long hint gives way first.
                (name(command).font(.subheadline)
                    + Text(command.hint.map { "  " + $0 } ?? "").font(.caption).foregroundColor(.secondary))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let label = command.sourceLabel {
                    Text(label)
                        .font(.caption2.weight(.medium))
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Color(uiColor: .tertiarySystemFill), in: Capsule())
                }
            }
            if !command.description.isEmpty {
                Text(command.description).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .contentShape(Rectangle())
    }

    /// `/name`, the part typed in bold.
    private func name(_ command: SlashCommand) -> Text {
        guard let range = command.matched(query) else { return Text("/" + command.name) }
        let name = command.name
        return Text("/" + name[..<range.lowerBound]) + Text(name[range]).bold() + Text(name[range.upperBound...])
    }
}

struct AttachmentTray: View {
    @Environment(AppModel.self) private var model
    @Binding var attachments: [OutgoingAttachment]
    /// A tap on a photo: opens it to edit.
    var edit: ((Int) -> Void)? = nil
    /// After an attachment was removed, at its index.
    var removed: ((Int) -> Void)? = nil

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(Array(attachments.enumerated()), id: \.offset) { index, attachment in
                    ZStack(alignment: .topTrailing) {
                        chip(attachment)
                            .frame(width: 64, height: 64)
                            .background(Quiet.paper3)
                            .clipShape(RoundedRectangle(cornerRadius: Quiet.Metrics.chipRadius))
                            .contentShape(Rectangle())
                            .onTapGesture {
                                guard attachment.kind == .photo, let edit else { return }
                                Haptics.select()
                                edit(index)
                            }
                            .accessibilityElement(children: .ignore)
                            .accessibilityLabel(attachment.kind == .photo ? "Photo \(index + 1)" : attachment.fileName ?? "Attachment")
                            .accessibilityHint(attachment.kind == .photo && edit != nil ? "Opens it to draw on, crop, or turn" : "")
                            .accessibilityAddTraits(attachment.kind == .photo && edit != nil ? .isButton : [])
                            .accessibilityIdentifier("attachment-\(index)")
                        Button {
                            Staging.remove(attachments[index].file)
                            attachments.remove(at: index)
                            removed?(index)
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(.white)
                                .frame(width: 20, height: 20)
                                .background(Color.black.opacity(0.6), in: RoundedRectangle(cornerRadius: 4))
                                .padding(4)
                                // Drawn small, hit as large as a finger.
                                .contentShape(Rectangle().inset(by: -10))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Remove attachment")
                    }
                }
                // A video converting or a file copying, until it joins them.
                ForEach(0..<model.preparing, id: \.self) { _ in
                    VStack(spacing: 4) {
                        ProgressView().controlSize(.small)
                        Text("Preparing").font(.caption2).foregroundStyle(Quiet.muted)
                    }
                    .frame(width: 64, height: 64)
                    .background(Quiet.paper3)
                    .clipShape(RoundedRectangle(cornerRadius: Quiet.Metrics.chipRadius))
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("attachment-preparing")
                }
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 4)
        }
    }

    @ViewBuilder
    private func chip(_ attachment: OutgoingAttachment) -> some View {
        if attachment.kind == .photo, let image = attachment.preview {
            Image(uiImage: image).resizable().scaledToFill()
        } else if attachment.kind == .video {
            VStack(spacing: 4) {
                Image(systemName: "video.fill").font(.title2)
                if let ms = attachment.durationMs {
                    Text(MarkFormat.duration(ms)).font(.caption2).monospacedDigit()
                }
            }
            .foregroundStyle(Quiet.ink2)
            .accessibilityLabel("Video")
        } else {
            VStack(spacing: 4) {
                Image(systemName: "doc.fill").font(.title2)
                Text(attachment.fileName ?? "File").font(.caption2).lineLimit(2)
            }
            .padding(6)
        }
    }
}

struct CameraPicker: UIViewControllerRepresentable {
    var picked: (UIImage) -> Void
    @Environment(\.dismiss) private var dismiss

    func makeUIViewController(context: Context) -> UIImagePickerController {
        let picker = UIImagePickerController()
        picker.sourceType = .camera
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ controller: UIImagePickerController, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    final class Coordinator: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
        let parent: CameraPicker
        init(_ parent: CameraPicker) { self.parent = parent }

        func imagePickerController(
            _ picker: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
        ) {
            if let image = info[.originalImage] as? UIImage { parent.picked(image) }
            parent.dismiss()
        }

        func imagePickerControllerDidCancel(_ picker: UIImagePickerController) { parent.dismiss() }
    }
}

/// Modes beside the message field: talk instead of typing.
struct ComposerModes: View {
    @Environment(AppModel.self) private var model
    let topic: String?
    /// The agent's model and effort, as chips ahead of the modes.
    var facts: ChatFacts? = nil
    /// Icon-only, for the working line.
    var compact = false
    /// Its voice button; the settings line stays while the agent works.
    var voice = true
    @State private var inspecting = false

    var body: some View {
        if compact {
            HStack(spacing: 6) { buttons }
        } else {
            HStack(spacing: 8) {
                if let facts, let topic {
                    ComposerSettings(facts: facts, permission: model.feed(topic).topic?.permissionMode) { inspecting = true }
                        .sheet(isPresented: $inspecting, onDismiss: { facts.read(model, topic: topic) }) { AgentInfoSheet(topic: topic).environment(model) }
                }
                buttons
                Spacer()
            }
            .padding(.horizontal, 16)
            .padding(.top, 8)
        }
    }

    @ViewBuilder
    private var buttons: some View {
        if model.voiceModeOn, voice {
            Button {
                Haptics.select()
                model.startVoiceMode(topic: topic)
            } label: {
                mode("Voice", symbol: "waveform", active: false)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Voice")
            .accessibilityHint("Talk with the agent and hear its replies")
            .accessibilityIdentifier("voice-mode")
        }
    }

    @ViewBuilder
    private func mode(_ text: String, symbol: String, active: Bool) -> some View {
        if compact {
            // A bare icon, the working line's height: 44 points around it take the tap.
            Image(systemName: symbol)
                .font(.footnote.weight(.medium))
                .foregroundStyle(active ? Quiet.ink : Quiet.ink2)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        } else {
            // Plain text beside the model line, no chip.
            HStack(spacing: 4) {
                Image(systemName: symbol).imageScale(.small)
                Text(text)
            }
            .font(Quiet.Fonts.meta)
            .foregroundStyle(active ? Quiet.ink : Quiet.muted)
            .frame(minHeight: 32)
            .contentShape(Rectangle())
        }
    }
}
