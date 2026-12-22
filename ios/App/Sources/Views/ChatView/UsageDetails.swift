import SwiftUI
import VendettaKit

/// The agent's own figures as they are read: while a sheet shows them they are read again every
/// 10 seconds, and on returning to the app.
@MainActor
@Observable
final class AgentInfoReader {
    let topic: String
    private(set) var info: AgentInfo?
    private(set) var failure: String?
    /// When the figures shown arrived.
    private(set) var readAt: Date?
    /// The last read failed, so the figures shown are older than it.
    private(set) var stale = false
    /// The owner asked for the read that is out: it shows, and its failure says so.
    private(set) var asked = false
    /// The read that is out, which another joins rather than doubles.
    @ObservationIgnored private var reading: Task<Void, Never>?

    static let rereadNanoseconds: UInt64 = 10_000_000_000

    init(topic: String) { self.topic = topic }

    /// Reads the agent's figures, or waits for the read already out. A failed
    /// read keeps the figures shown and the sheet says since when; one the owner
    /// asked for also shows for at least a moment, and its failure is a toast.
    func read(_ model: AppModel, asked: Bool) async {
        let tapped = Date()
        if asked { self.asked = true }
        if let reading {
            await reading.value
        } else {
            let task = Task { await fetch(model) }
            reading = task
            await task.value
            reading = nil
        }
        guard asked else { return }
        let left = 0.4 - Date().timeIntervalSince(tapped)
        if left > 0 { try? await Task.sleep(nanoseconds: UInt64(left * 1_000_000_000)) }
        self.asked = false
    }

    private func fetch(_ model: AppModel) async {
        switch await model.agentInfo(topic: topic) {
        case .success(let value):
            info = value
            failure = nil
            readAt = Date()
            stale = false
        case .failure(let error):
            if info == nil {
                failure = error.message
                return
            }
            stale = true
            if asked {
                Haptics.error()
                model.toast = .init(text: error.message, isError: true)
            }
        }
    }
}

/// The rest of what an agent records about itself: its model's detail and logins, the session's
/// tokens, its plan and credits, and how old the figures are.
struct UsageDetails: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let reader: AgentInfoReader

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                if let info = reader.info {
                    if info.supported == false {
                        Text("Vendetta can't read usage for \(info.providerName) agents yet.")
                            .font(Quiet.Fonts.label).foregroundStyle(Quiet.ink2).padding(.top, 16)
                    } else {
                        content(info)
                    }
                } else {
                    InfoUnread(reader: reader)
                }
            }
            .padding(.horizontal, 16)
            .padding(.bottom, 24)
        }
        .background { Quiet.paper.ignoresSafeArea() }
        .navigationTitle("Usage")
        .navigationBarTitleDisplayMode(.inline)
    }

    @ViewBuilder private func content(_ info: AgentInfo) -> some View {
        InfoSection(title: "Model") {
            FactRow(label: "Model", value: info.model?.name ?? info.model?.id ?? "Not recorded")
            FactRow(label: "Provider") {
                HStack(spacing: 6) {
                    ProviderIcon(provider: info.provider ?? "", size: 14).accessibilityHidden(true)
                    Text(info.modelProviderName)
                }
            }
            if let effort = info.model?.effort { FactRow(label: "Effort", value: effort) }
            if let detail = info.model?.detail { FactRow(label: "Detail", value: detail) }
            if let logins = info.loginsLine {
                FactRow(label: "Logins", value: logins).accessibilityIdentifier("agent-info-logins")
            }
        }
        InfoSection(title: "Context") { InfoContext(context: info.context) }
        if let session = info.session {
            InfoSection(title: "This session") { rows(self.session(session)) }
        }
        let limits = info.limits ?? []
        let more = self.more(info)
        if !limits.isEmpty || !more.isEmpty {
            InfoSection(title: "Plan limits") {
                ForEach(limits) { InfoLimit(limit: $0) }
                rows(more)
            }
        }
        Group {
            if let asOf = info.asOfMs {
                Text("From the agent's own records, as of \(Date(timeIntervalSince1970: TimeInterval(asOf) / 1000), format: .relative(presentation: .named)).")
            } else {
                Text("From the agent's own records.")
            }
        }
        .font(Quiet.Fonts.meta)
        .foregroundStyle(Quiet.muted)
        .padding(.top, 20)
    }

    private func rows(_ rows: [(label: String, value: String)]) -> some View {
        ForEach(Array(rows.enumerated()), id: \.offset) { _, row in FactRow(label: row.label, value: row.value) }
    }

    private func session(_ session: AgentInfo.Session) -> [(label: String, value: String)] {
        var rows: [(label: String, value: String)] = []
        if let input = session.input { rows.append(("Input", AgentInfo.tokens(input))) }
        if let output = session.output {
            let thinking = session.reasoning.flatMap { $0 > 0 ? " · \(AgentInfo.tokens($0)) thinking" : nil } ?? ""
            rows.append(("Output", AgentInfo.tokens(output) + thinking))
        }
        if let read = session.cacheRead { rows.append(("Cache read", AgentInfo.tokens(read))) }
        if let write = session.cacheWrite { rows.append(("Cache write", AgentInfo.tokens(write))) }
        if let responses = session.responses { rows.append(("Responses", "\(responses)")) }
        if let cost = session.costUSD { rows.append(("Cost", cost.formatted(.currency(code: "USD")))) }
        return rows
    }

    /// The plan and credits, under the limits.
    private func more(_ info: AgentInfo) -> [(label: String, value: String)] {
        var rows: [(label: String, value: String)] = []
        if let plan = info.plan { rows.append(("Plan", AgentInfo.planName(plan))) }
        if let credits = info.credits, credits.unlimited == true || credits.balance != nil {
            rows.append(("Credits", credits.unlimited == true ? "Unlimited" : credits.balance ?? ""))
        }
        return rows
    }
}

/// Nothing read yet: a spinner, or why it could not be.
struct InfoUnread: View {
    let reader: AgentInfoReader

    var body: some View {
        if let failure = reader.failure {
            Label(failure, systemImage: "exclamationmark.triangle")
                .font(Quiet.Fonts.label).foregroundStyle(Quiet.ink2).padding(.vertical, 12)
        } else {
            ProgressView().frame(maxWidth: .infinity).padding(.vertical, 16)
        }
    }
}

/// How full the agent's context window is.
struct InfoContext: View {
    let context: AgentInfo.Context?

    var body: some View {
        if let used = context?.used {
            if let fraction = context?.fraction, let window = context?.window {
                InfoMeter(
                    label: "Context", used: fraction,
                    note: "\(AgentInfo.tokens(used)) of \(AgentInfo.tokens(window)) tokens")
            } else {
                FactRow(label: "Context", value: "\(AgentInfo.tokens(used)) tokens used")
            }
        } else {
            FactRow(label: "Context", value: "Not recorded")
        }
    }
}

/// One of the plan's limits, and when it resets.
struct InfoLimit: View {
    let limit: AgentInfo.Limit

    var body: some View {
        InfoMeter(
            label: [limit.name, limit.scope].compactMap { $0 }.joined(separator: " · "), used: limit.usedPercent.map { $0 / 100 },
            note: limit.resetsAtMs.map {
                let left = AgentInfo.countdown(to: $0)
                return left == "now" ? "Resets now" : "Resets in \(left)"
            },
            asOf: limit.asOfMs)
    }
}

/// A share used, in words and as a bar that fills: amber from 80%, red from 95%.
struct InfoMeter: View {
    let label: String
    let used: Double?
    var note: String? = nil
    var asOf: Int64? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack(alignment: .firstTextBaseline) {
                Text(label).font(Quiet.Fonts.label).foregroundStyle(Quiet.ink2)
                Spacer(minLength: 12)
                Text(used.map { "\(Int(($0 * 100).rounded()))% used" } ?? "Not known")
                    .font(Quiet.Fonts.figure).foregroundStyle(Quiet.ink)
            }
            Capsule().fill(Quiet.paper3).frame(height: 5)
                .overlay(alignment: .leading) {
                    GeometryReader { bar in Capsule().fill(fill).frame(width: bar.size.width * min(max(used ?? 0, 0), 1)) }
                }
                .accessibilityHidden(true)
            if note != nil || asOf != nil {
                HStack {
                    if let note { Text(note).monospacedDigit() }
                    Spacer(minLength: 8)
                    if let asOf {
                        Text("Read \(Date(timeIntervalSince1970: TimeInterval(asOf) / 1000), format: .relative(presentation: .named))")
                    }
                }
                .font(Quiet.Fonts.meta).foregroundStyle(Quiet.muted)
            }
        }
        .padding(.vertical, 10)
        .accessibilityElement(children: .combine)
    }

    private var fill: Color {
        let used = used ?? 0
        return used >= 0.95 ? Quiet.alarm : used >= 0.8 ? Quiet.ask : Quiet.ready
    }
}

/// A sheet's block of facts under its name.
struct InfoSection<Content: View>: View {
    let title: String
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(title).font(Quiet.Fonts.section).foregroundStyle(Quiet.muted)
                .padding(.bottom, 4)
                .accessibilityAddTraits(.isHeader)
            Hairline()
            content
        }
        .padding(.top, 22)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// One fact: its name in the second grey, its value in ink, and what a tap does by its sign.
struct FactRow<Value: View>: View {
    enum Tap { case none, menu, opens }
    let label: String
    var tap = Tap.none
    @ViewBuilder var value: Value
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(spacing: 0) {
            let row = typeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2)) : AnyLayout(HStackLayout(alignment: .center, spacing: 12))
            row {
                Text(label).font(Quiet.Fonts.label).foregroundStyle(Quiet.ink2).fixedSize()
                    .frame(maxWidth: typeSize.isAccessibilitySize ? .infinity : nil, alignment: .leading)
                HStack(spacing: 6) {
                    value.font(Quiet.Fonts.figure).foregroundStyle(Quiet.ink)
                        .multilineTextAlignment(typeSize.isAccessibilitySize ? .leading : .trailing)
                    if tap != .none {
                        Image(systemName: tap == .menu ? "chevron.up.chevron.down" : "chevron.right")
                            .font(.system(size: 11, weight: .semibold)).foregroundStyle(Quiet.faint)
                            .accessibilityHidden(true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: typeSize.isAccessibilitySize ? .leading : .trailing)
            }
            .padding(.vertical, 8)
            .frame(minHeight: 44)
            Hairline()
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

extension FactRow where Value == Text {
    init(label: String, value: String, tap: Tap = .none) {
        self.init(label: label, tap: tap) { Text(value) }
    }
}
