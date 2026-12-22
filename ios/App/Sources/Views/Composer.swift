import VendettaKit
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

struct Composer: View {
    @Environment(AppModel.self) private var model
    @Environment(\.pickerSpace) private var pickerSpace
    let topic: String?
    @Binding var replyTo: Message?
    /// A Progress item replied to instead, as the strip and cards offer.
    @Binding var replyItem: ProgressReply?
    @State private var text = ""
    /// Saves the draft once typing pauses: every chat row shows drafts, so a
    /// save per keystroke would redraw them all.
    @State private var drafting: Task<Void, Never>?
    @State private var attachments: [OutgoingAttachment] = []
    /// This composer, as its chat's feed knows who set its reply (`ChatFeed.reply`).
    @State private var me = UUID()
    /// The agent's model, effort and context use, for the chips and the ring.
    var facts = ChatFacts()
    static let expandWidth: CGFloat = 32

    /// The quoted message's quote and who wrote it, as its chat keeps them
    /// (`ChatFeed.replyQuote`): an edit or a growing turn while the owner
    /// writes quotes it again.
    private var replyQuote: QuoteLine {
        replyTo.flatMap { model.feed($0.topic).replyQuote } ?? QuoteLine(text: "Message", from: nil)
    }
    /// The text takes more than one line: the expand button shows.
    @State private var multiline = false
    @State private var expanded = false
    @State private var recorder = VoiceRecorder()
    @State private var cancelRecording = false
    /// How far the held voice button has slid left; the bar's cancel hint follows it.
    @State private var recordingSlide: CGFloat = 0
    /// Agents and tasks picked with @, referenced when the message goes.
    @State private var mentioned: [Mention] = []
    /// Who else sees a shared chat was asked for since it opened.
    @State private var askedPeople = false
    @State private var focused = false
    /// The attached photo open in the editor.
    @State private var editing: EditingPhoto?
    /// The agent's turn runs: Stop ends it, and Queue keeps what is typed for after it.
    var running = false
    /// The agent is starting: what is typed goes to the chat's queue, which
    /// goes on after its first turn; photos, files, and voice wait until it is ready.
    var queues = false
    /// The modes row shows above the field unless the working line carries it.
    var showsModes = true
    /// Kept for callers: the composer draws no rule above it (minimal style).
    var ruled = true

    /// Something is typed or attached: Send shows, enabled once it can go.
    private var drafted: Bool {
        !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachments.isEmpty
    }

    private var canSend: Bool {
        if let note {
            return note.blocked == nil && !model.notesSending.contains(topic ?? "")
        }
        if queues { return !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && attachments.isEmpty }
        // A video still preparing goes with the message, so it waits for it.
        return drafted && model.preparing == 0
    }

    /// Which of Stop, Queue, Send, and the voice button show now.
    private var buttons: ComposerButtons {
        ComposerButtons(
            recording: recorder.active, running: running && topic != nil, drafted: drafted, canSend: canSend,
            attached: !attachments.isEmpty, note: note != nil, queues: queues,
            transcription: model.listing.transcription)
    }

    /// The draft names a person of this shared chat: it goes to them as a note.
    private var note: NoteDraft? {
        model.noteDraft(topic: topic, text: text, attachments: attachments.count, replying: replying)
    }

    /// The message box quotes a message or a Progress item.
    private var replying: Bool { replyTo != nil || replyItem != nil }

    /// The chat's people, for the field's chips.
    private var peopleNames: [String] { model.people(of: topic).map(\.display_name) }

    var body: some View {
        VStack(spacing: 0) {
            VStack(spacing: 0) {
                if let replyTo {
                    HStack {
                        ReplyQuote(text: replyQuote.text, from: replyQuote.from)
                        Spacer()
                        Button {
                            self.replyTo = nil
                        } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                        }
                        .accessibilityLabel("Cancel reply")
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 8)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
                } else if let replyItem {
                    HStack {
                        ProgressItemQuote(text: replyItem.text)
                        Spacer()
                        Button {
                            self.replyItem = nil
                        } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                        }
                        .accessibilityLabel("Cancel reply")
                        .accessibilityIdentifier("cancel-progress-reply")
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 8)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
                }
                if !attachments.isEmpty || model.preparing > 0 {
                    AttachmentTray(attachments: $attachments, edit: { editing = EditingPhoto(index: $0) }, removed: removed)
                        .transition(.move(edge: .bottom).combined(with: .opacity))
                }
            }
            .modifier(GivesWay(part: .attached, space: pickerSpace))
            // Commands do not go as replies, so none are offered while replying.
            if let topic, let query = focused && !recorder.active && !replying ? SlashCommand.typing(in: text) : nil,
               CommandPicker.shows(model.slashCommands(topic: topic), query) {
                CommandPicker(topic: topic, query: query) { command in
                    Haptics.select()
                    text = command.inserted
                }
                .transition(.move(edge: .bottom).combined(with: .opacity))
            } else if let term = focused && !recorder.active ? Mention.typing(in: text) : nil {
                MentionPicker(topic: topic, term: term, photos: photos) { mention in
                    Haptics.select()
                    text = mention.inserted(into: text)
                    // Photos are named by their place, read again as the message
                    // goes; people by the text, as a note.
                    if mention.kind == .agent || mention.kind == .task { mentioned.append(mention) }
                }
                .onAppear(perform: askPeople)
                .transition(.move(edge: .bottom).combined(with: .opacity))
            } else if !recorder.active && showsModes {
                ComposerModes(topic: topic, facts: facts, voice: !running)
            }
            if let note, !recorder.active {
                NoteWarning(blocked: note.blocked)
                    .transition(.opacity)
            }
            // The voice button keeps its place while recording, so its gesture
            // survives the bar replacing the text field. Every button sits inside
            // the field's box, as in the web client.
            HStack(alignment: .bottom, spacing: 4) {
                if recorder.active {
                    RecordingBar(recorder: recorder, cancelling: cancelRecording, slide: recordingSlide, boxed: true) {
                        _ = recorder.finish(cancel: true)
                        Haptics.select()
                    }
                    .transition(.move(edge: .trailing).combined(with: .opacity))
                } else {
                    if !queues { AttachButton(attachments: $attachments) }
                    ComposerField(
                        text: $text, focused: $focused, placeholder: placeholder, chips: peopleNames,
                        multiline: { lines in withAnimation(.quietMotion) { multiline = lines } }, pasted: attach
                    )
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 12)
                    .frame(minHeight: 44)
                    .accessibilityIdentifier("composer")
                }
                actionButtons
            }
            // A multi-line text leaves room above Send for the expand button.
            .frame(minHeight: multiline && !recorder.active ? Self.expandWidth + 44 : nil, alignment: .bottom)
            .padding(4)
            .background(Quiet.paper2, in: RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius))
            .overlay(alignment: .topTrailing) {
                // Expand: in the box's top-right corner once the text
                // runs past a line, over the column Send sits at the foot of.
                if multiline && !recorder.active {
                    Button {
                        Haptics.select()
                        expanded = true
                    } label: {
                        Image(systemName: "arrow.up.left.and.arrow.down.right")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(Quiet.muted)
                            .frame(width: Self.expandWidth, height: Self.expandWidth)
                            .contentShape(Rectangle().inset(by: -6))
                    }
                    .buttonStyle(.plain)
                    .padding(4)
                    .accessibilityLabel("Expand")
                    .accessibilityHint("Writes in full screen")
                    .accessibilityIdentifier("expand-composer")
                    .transition(.opacity)
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 4)
            .padding(.bottom, 12)
        }
        .background(Quiet.paper)
        .animation(.quietMotion, value: canSend)
        .animation(.quietMotion, value: running)
        .animation(.quietMotion, value: recorder.active)
        .animation(.quietMotion, value: replyTo?.id)
        .animation(.quietMotion, value: replyItem)
        .animation(.quietMotion, value: attachments.count)
        .animation(.quietMotion, value: note != nil)
        .onDisappear { _ = recorder.finish(cancel: true) }
        .fullScreenCover(isPresented: $expanded) {
            ExpandedComposer(
                text: $text, attachments: $attachments, placeholder: placeholder,
                title: topic.map { model.listing.displayName($0) } ?? "Vendetta", send: send,
                voice: model.listing.transcription && !queues ? { note in
                    model.send(text: "", topic: topic, replyTo: replyTo?.id, progressItem: replyItem, attachments: [note])
                    replyTo = nil
                    replyItem = nil
                } : nil
            )
            .environment(model)
        }
        .onChange(of: replyTo?.id) { _, id in if id != nil { focused = true } }
        .onChange(of: [replyTo?.topic, replyTo?.id], initial: true) { old, new in
            if old[0] != new[0] || new[1] == nil { model.feed(old[0]).composerGone(me, model.state) }
            if let id = new[1] { model.feed(new[0]).reply(to: id, by: me, model.state) }
        }
        .onChange(of: replyItem) { _, item in if item != nil { focused = true } }
        .onAppear {
            if text.isEmpty { text = model.draft(topic) }
            takeForward()
            if attachments.isEmpty { attachments = model.draftAttachments(topic) }
            // A kept draft may already name someone.
            if text.contains("@") { askPeople() }
        }
        // A chat opened before its state arrived learns only then that it is shared.
        .onChange(of: model.isSharedChat(topic)) { _, shared in
            if shared && text.contains("@") { askPeople() }
        }
        .onChange(of: model.draftForward?.id) { _, _ in takeForward() }
        .onChange(of: attachments) { _, attachments in model.setDraftAttachments(attachments, for: topic) }
        .editsPhotos($attachments, editing: $editing)
        .onChange(of: text) { _, text in
            drafting?.cancel()
            drafting = Task {
                try? await Task.sleep(nanoseconds: 400_000_000)
                if !Task.isCancelled { model.setDraft(text, for: topic) }
            }
        }
        .onDisappear {
            drafting?.cancel()
            model.setDraft(text, for: topic)
            // A reply left pending stops its chat quoting once no composer shows it.
            model.feed(replyTo?.topic).composerGone(me, model.state)
        }
    }

    /// A forward's draft for this chat, put in the field in place of what it held (it already follows that).
    private func takeForward() {
        guard let forward = model.draftForward, forward.topic == ChatState.key(topic) else { return }
        model.draftForward = nil
        drafting?.cancel()
        text = forward.text
        focused = true
    }

    @ViewBuilder
    private var actionButtons: some View {
        // While the turn runs and nothing is typed or attached: Stop, beside the voice button.
        // Once text is typed: Queue beside Send; with attachments, Send alone.
        let shown = buttons
        if shown.contains(.stop), let topic {
            Button { Task { await model.interrupt(topic: topic) } } label: {
                Image(systemName: "stop.fill")
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(Quiet.ink)
                    .frame(width: 44, height: 44)
                    .background(Quiet.paper3, in: RoundedRectangle(cornerRadius: Quiet.Metrics.chipRadius))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .opacity(model.interrupting.contains(topic) ? 0.5 : 1)
            .disabled(model.interrupting.contains(topic))
            .accessibilityLabel("Stop")
            .accessibilityHint("Ends the agent's turn; it keeps running")
            .accessibilityIdentifier("stop-turn")
            .transition(.scale.combined(with: .opacity))
        }
        // While the turn runs with text typed: Queue for after it, beside Send, quieter than it.
        if shown.contains(.queue) {
            Button(action: enqueue) {
                Image(systemName: "text.badge.plus")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(Quiet.ink)
                    .frame(width: 44, height: 44)
                    .background(Quiet.paper2, in: RoundedRectangle(cornerRadius: Quiet.Metrics.chipRadius))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Queue for After This Turn")
            .accessibilityHint("Sends it once the agent's turn ends")
            .accessibilityIdentifier("queue-turn")
            .transition(.scale.combined(with: .opacity))
        }
        // The voice button stays in one branch, so a recording's hold survives.
        if shown.contains(.send) {
            // Where Vendetta transcribes nothing, Send stands in for the voice button.
            Button(action: send) {
                Image(systemName: queues ? "text.badge.plus" : "arrow.up")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(canSend ? Color.onApp : Quiet.muted)
                    .frame(width: 44, height: 44)
                    .background(canSend ? Color.app : Quiet.paper3, in: RoundedRectangle(cornerRadius: Quiet.Metrics.chipRadius))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(!canSend)
            .accessibilityLabel(queues ? "Queue" : note == nil ? "Send" : "Send Note")
            .accessibilityHint(queues ? "Sends it once the agent is ready" : note == nil ? "" : "Only the people it names see it")
            .accessibilityIdentifier("send")
            .transition(.scale.combined(with: .opacity))
        } else if shown.contains(.voice) {
            voiceButton
        }
    }

    private var voiceButton: some View {
        VoiceButton(recorder: recorder, cancelling: $cancelRecording, slide: $recordingSlide, boxed: true) { note in
            model.send(text: "", topic: topic, replyTo: replyTo?.id, progressItem: replyItem, attachments: [note])
            replyTo = nil
            replyItem = nil
        }
        .transition(.scale.combined(with: .opacity))
    }

    private var placeholder: String {
        if replyTo?.replyPrompt == true || replyTo?.question != nil { return "Your answer" }
        if queues { return "Queue a message" }
        return topic == nil ? "Message Vendetta" : "Message"
    }

    /// Adds the text to the chat's queue; it goes once the agent's turn ends.
    private func enqueue() {
        guard let topic else { return }
        let typed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !typed.isEmpty else { return }
        let mentions = Mention.references(typed, mentions: mentioned)
        Haptics.send()
        text = ""
        mentioned = []
        Task {
            if await model.queue("add", topic: topic, text: typed, mentions: mentions) == false {
                text = typed
            }
        }
    }

    /// The attachments that are photos, by their number from 1 as `@Photo N`
    /// names them, with their small copies.
    private var photos: [(number: Int, preview: UIImage?)] {
        attachments.enumerated().filter { $0.element.kind == .photo }.map { ($0.offset + 1, $0.element.preview) }
    }

    /// An attachment left: its `@Photo` references go, and later ones count one lower.
    private func removed(_ index: Int) {
        let rewritten = Mention.photoRemoved(text, removed: index + 1)
        if rewritten != text { text = rewritten }
    }

    /// Who else sees a shared chat, asked once each time it opens.
    private func askPeople() {
        guard !askedPeople, let topic, model.isSharedChat(topic) else { return }
        askedPeople = true
        Task { await model.refreshChatPeople(topic) }
    }

    private func send() {
        if queues {
            enqueue()
            return
        }
        if let note {
            sendNote(note)
            return
        }
        let mentions = Mention.references(text, mentions: mentioned)
        let pictures = Mention.photoReferences(text, photos: photos.map(\.number))
        model.send(
            text: text, topic: topic, replyTo: replyTo?.id, progressItem: replyItem, attachments: attachments,
            mentions: .array((mentions.array ?? []) + (pictures.array ?? [])))
        text = ""
        mentioned = []
        attachments = []
        replyTo = nil
        replyItem = nil
    }

    /// A note goes to the people it names; the draft stays until Vendetta took it.
    private func sendNote(_ note: NoteDraft) {
        guard let topic, note.blocked == nil, !model.notesSending.contains(topic) else { return }
        let typed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            guard await model.addNote(topic: topic, text: typed, mentions: note.mentions) else { return }
            if text.trimmingCharacters(in: .whitespacesAndNewlines) == typed {
                text = ""
                mentioned = []
                model.setDraft("", for: topic)
            }
        }
    }

    /// Pasted pictures, videos, and files join the attachments as picked ones do, within the same ten.
    private func attach(_ pasted: PastedItems) {
        AttachButton.attach(pasted, to: $attachments, model: model)
    }
}

/// The composer's buttons beside the field, from what it holds and the chat's turn.
struct ComposerButtons: OptionSet {
    let rawValue: Int
    static let stop = ComposerButtons(rawValue: 1)
    static let queue = ComposerButtons(rawValue: 2)
    static let send = ComposerButtons(rawValue: 4)
    static let voice = ComposerButtons(rawValue: 8)

    init(rawValue: Int) { self.rawValue = rawValue }

    /// While the turn runs and nothing is typed or attached: Stop, beside the voice button.
    /// Once text is typed: Queue beside Send; with attachments, Send alone.
    /// Where Vendetta transcribes nothing, Send stands in for the voice button.
    init(recording: Bool, running: Bool, drafted: Bool, canSend: Bool, attached: Bool,
         note: Bool, queues: Bool, transcription: Bool) {
        var shown: ComposerButtons = []
        if !recording, running, !drafted { shown.insert(.stop) }
        if !recording, running, canSend, !attached, !note { shown.insert(.queue) }
        if !recording && (drafted || queues || (!transcription && !running)) {
            shown.insert(.send)
        } else if transcription || recording {
            shown.insert(.voice)
        }
        self = shown
    }
}
