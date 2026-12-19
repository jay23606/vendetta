import SwiftUI
import VendettaKit

/// The agent's plan as one line above the composer: "Plan 3/5 · current step". A tap opens the plan.
struct PlanBarLine: View {
    let bar: PlanBar
    let progress: WireProgress?
    @State private var open = false

    var body: some View {
        Button {
            Haptics.select()
            open = true
        } label: {
            HStack(spacing: 6) {
                Text("Plan").foregroundStyle(Quiet.ink2)
                Text("\(bar.done)/\(bar.total)").font(Quiet.Fonts.time).foregroundStyle(Quiet.muted)
                if let step = bar.step {
                    Text("·").foregroundStyle(Quiet.faint)
                    // The status is the small mark's tone; the step stays in secondary ink.
                    Image(systemName: bar.blocked ? "exclamationmark.circle.fill" : "circle.fill")
                        .font(.system(size: bar.blocked ? 10 : 6)).foregroundStyle(bar.blocked ? Quiet.alarm : Quiet.live)
                    Text(step).foregroundStyle(Quiet.muted).lineLimit(1)
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.up").font(.system(size: 10, weight: .semibold)).foregroundStyle(Quiet.faint)
            }
            .font(Quiet.Fonts.meta)
            .padding(.horizontal, 16)
            .frame(maxWidth: .infinity, minHeight: 36, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(Quiet.paper)
        .accessibilityLabel("Plan \(bar.done) of \(bar.total)\(bar.step.map { ", \($0)" } ?? "")")
        .accessibilityHint("Opens the plan")
        .accessibilityIdentifier("plan-bar")
        .sheet(isPresented: $open) {
            NavigationStack {
                ScrollView {
                    if let progress { ProgressList(progress: progress).padding(.horizontal, Quiet.Metrics.gutter) }
                }
                .background { Quiet.paper.ignoresSafeArea() }
                .navigationTitle("Plan")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { open = false } } }
            }
            .presentationDetents([.medium, .large])
        }
    }
}

/// Messages sent while the agent works, as cards above the composer: Send now · Edit · ✕ where the
/// kit says the message's place allows them.
struct QueuedCardsView: View {
    @Environment(AppModel.self) private var model
    let topic: String
    let queued: Queued
    @State private var editing: QueuedCard?
    @State private var text = ""

    var body: some View {
        VStack(spacing: 0) {
            ForEach(queued.cards) { card in
                HStack(spacing: 10) {
                    Text(card.sending ? "Sending" : "Queued").font(Quiet.Fonts.meta).foregroundStyle(Quiet.faint)
                    Text(card.text).font(.footnote).foregroundStyle(Quiet.ink2).lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    ForEach(card.actions, id: \.self) { action in
                        Button { run(action, card) } label: {
                            Group {
                                switch action {
                                case .sendNow: Text("Send now")
                                case .edit: Text("Edit")
                                case .remove: Image(systemName: "xmark")
                                }
                            }
                            .font(Quiet.Fonts.meta).foregroundStyle(Quiet.muted)
                            .frame(minWidth: 28, minHeight: 36)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(label(action))
                        .accessibilityIdentifier("queued-\(action.rawValue)")
                    }
                }
                .padding(.horizontal, 16)
                .background { ZStack { Quiet.paper; Quiet.paper2.opacity(0.6) } }
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("queued-card")
            }
            if queued.paused {
                Button("Resume queue") { Task { await model.queue("resume", topic: topic) } }
                    .font(Quiet.Fonts.meta).foregroundStyle(Quiet.muted)
            }
        }
        .alert("Edit queued message", isPresented: Binding(get: { editing != nil }, set: { if !$0 { editing = nil } })) {
            TextField("Message", text: $text)
            Button("Save") {
                if let card = editing { Task { await model.queue("edit", topic: topic, id: card.id, text: text) } }
                editing = nil
            }
            Button("Cancel", role: .cancel) { editing = nil }
        }
    }

    private func label(_ action: QueuedCard.Action) -> String {
        switch action {
        case .sendNow: "Send now"
        case .edit: "Edit"
        case .remove: "Remove"
        }
    }

    private func run(_ action: QueuedCard.Action, _ card: QueuedCard) {
        Haptics.select()
        switch (action, card.waits) {
        case (.edit, _):
            text = card.text
            editing = card
        case (.remove, .queue): Task { await model.queue("remove", topic: topic, id: card.id) }
        case (.remove, .harness): model.pressWaiting(card.id, topic: topic, data: "n:cancel")
        case (.sendNow, _): model.pressWaiting(card.id, topic: topic, data: "n:now")
        }
    }
}

extension AppModel {
    /// A button on a message the harness holds while the agent works (`press`).
    func pressWaiting(_ message: String, topic: String, data: String) {
        send(.object([
            "type": "press", "topic": .string(topic), "message": .string(message), "data": .string(data),
            "request": .string(UUID().uuidString),
        ]))
    }
}
