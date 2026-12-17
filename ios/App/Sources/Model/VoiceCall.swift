import Foundation
import Observation
import VendettaKit

// A voice call (docs/app-protocol.md, Voice conversation): the server's session, and the
// transport module of the kind the provider picked, which carries the audio and the
// provider's events.

/// What a transport module tells the call.
@MainActor
struct VoiceTransportEvents {
    /// Audio started or stopped playing.
    var speaking: (Bool) -> Void
    /// The owner spoke over the voice: what was queued is gone.
    var interrupted: () -> Void
    /// Words the provider heard (`owner`) or spoke.
    var transcript: (_ owner: Bool, _ text: String) -> Void
    /// The transport closed.
    var closed: () -> Void
    /// It can't go on, saying why: the microphone is unavailable.
    var failed: (String) -> Void
    /// A client event for the provider, as `voice_provider`.
    var send: ([String: JSON]) -> Void
    /// Something the screen shows changed.
    var changed: () -> Void
}

/// What a transport module reads of the call each tick.
@MainActor
protocol VoiceCallView: AnyObject {
    var playing: Bool { get }
    var hearing: Bool { get }
    var thinking: Bool { get }
}

/// An open transport.
@MainActor
protocol VoiceTransport: AnyObject {
    /// A provider event from `voice_provider`.
    func event(_ event: [String: JSON])
    /// Called every tick and after each change.
    func tick(_ call: any VoiceCallView)
    func setMuted(_ muted: Bool)
    /// 0 to 1.
    var inputLevel: Float { get }
    /// 0 to 1.
    var outputLevel: Float { get }
    /// The owner is speaking now.
    func ownerSpeaking(at now: TimeInterval) -> Bool
    func end()
}

/// One wire protocol to a provider (`transport.kind`).
@MainActor
protocol VoiceTransportModule {
    var kind: String { get }
    /// Connects with the kind's fields from `voice_started`.
    func open(_ fields: [String: JSON], events: VoiceTransportEvents) async throws -> any VoiceTransport
}

/// What the call needs of the app.
@MainActor
struct VoiceCallHost {
    var request: ([String: JSON]) async -> AppModel.RequestOutcome
    var send: (JSON) -> Void
    var toast: (_ text: String, _ error: Bool) -> Void
    /// The call ended; the app lets it go.
    var ended: (VoiceCall) -> Void
}

@MainActor
@Observable
final class VoiceCall: VoiceCallView {
    /// What the screen shows: the server's phase, with what this device hears and plays over it.
    enum Phase: Equatable {
        case starting, connecting, listening, hearing, thinking, speaking, muted, ended

        init(_ stage: VoiceCallStage) {
            switch stage {
            case .starting: self = .starting
            case .connecting: self = .connecting
            case .listening: self = .listening
            case .hearing: self = .hearing
            case .thinking: self = .thinking
            case .speaking: self = .speaking
            case .muted: self = .muted
            case .ended: self = .ended
            }
        }
    }

    /// The server's reasons, and `failed`: it never started or never connected.
    enum EndReason: Equatable {
        case server(WireVoiceCallEnd)
        case failed

        init(_ name: String) {
            self = WireVoiceCallEnd(rawValue: name).map { .server($0) } ?? .failed
        }
    }

    /// When the transport closes, the server's reason may follow this late; shorter in tests.
    @ObservationIgnored var closeGrace: TimeInterval = VoiceCall.constants.closeGrace
    static var tickInterval: TimeInterval { constants.tick }
    /// Voice's times, as the kit has them: asked once.
    static let constants = voiceConstants()

    private(set) var phase: Phase = .starting
    private(set) var session: String?
    /// The agent talked to; nil for the Master.
    private(set) var topic: String?
    /// That agent's state, as the server last said.
    private(set) var agent: AgentState?
    /// Audio is playing.
    private(set) var playing = false
    /// The owner is speaking.
    private(set) var hearing = false
    private(set) var thinking = false
    private(set) var muted = false
    private(set) var ending: EndReason?
    /// The owner's last words, as the provider heard them.
    private(set) var said: String?
    /// The voice's last words.
    private(set) var spoken: String?
    /// For tests: each barge-in.
    private(set) var interruptions = 0
    /// 0 to 1, for the orb: the voice while it speaks, the owner otherwise; as of the last tick.
    private(set) var level: Float = 0

    @ObservationIgnored private let host: VoiceCallHost
    @ObservationIgnored private let modules: [any VoiceTransportModule]
    @ObservationIgnored private let clock: () -> TimeInterval
    @ObservationIgnored private let ticks: Bool
    @ObservationIgnored private let call: VoiceCallSession
    @ObservationIgnored private(set) var link: (any VoiceTransport)?
    @ObservationIgnored private var timer: Timer?
    /// The request, then the transport's opening, for `start` to wait on.
    @ObservationIgnored private var settling: Task<Void, Never>?

    /// `clock` and `ticks: false` stand in for tests, which call `tick()` themselves.
    init(
        topic: String?, host: VoiceCallHost, modules: [any VoiceTransportModule],
        clock: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }, ticks: Bool = true
    ) {
        self.topic = topic
        self.host = host
        self.modules = modules
        self.clock = clock
        self.ticks = ticks
        call = VoiceCallSession(topic: topic, transports: modules.map(\.kind))
    }

    var ended: Bool { ending != nil }

    func start() async {
        run(call.start())
        while let settling {
            self.settling = nil
            await settling.value
        }
    }

    /// A `voice` event; another session's is ignored. The first may be any phase.
    func voice(_ event: WireVoiceCall) {
        guard let json = try? JSONEncoder().encode(event) else { return }
        run(call.voice(event: String(decoding: json, as: UTF8.self)))
    }

    /// A `voice_provider` event, for the transport.
    func provider(_ event: WireVoiceCallProvider) {
        run(call.provider(session: event.session, event: JSON.object(event.event).serialized()))
    }

    /// Follows the levels, then lets the transport act on them.
    func tick() {
        guard let link else { return }
        run(call.tick(input: link.inputLevel, output: link.outputLevel, speaking: link.ownerSpeaking(at: clock())))
    }

    /// Talks about another agent, or the Master for nil.
    func focus(_ topic: String?) { run(call.focus(topic: topic)) }

    /// Muted, the provider hears nothing; the voice still speaks.
    func setMuted(_ on: Bool) { run(call.setMuted(on: on)) }

    /// The owner ends it.
    func stop() { run(call.stop()) }

    /// The app's connection dropped, which ended the call on the server.
    func dropped() { run(call.dropped()) }

    /// What ending this way says; nil for an ending the owner chose or heard.
    static func ending(_ reason: EndReason) -> String? {
        switch reason {
        case .failed: nil
        case .server(let end): voiceCallEnding(reason: end.rawValue)
        }
    }

    // MARK: What the kit asks

    private func run(_ actions: [VoiceCallAction]) {
        let screen = call.view()
        let phase = Phase(screen.phase)
        if self.phase != phase { self.phase = phase }
        if session != screen.session { session = screen.session }
        if topic != screen.topic { topic = screen.topic }
        let agent = screen.agent.map(AgentState.init(rawValue:)) ?? nil
        if self.agent != agent { self.agent = agent }
        if playing != screen.playing { playing = screen.playing }
        if hearing != screen.hearing { hearing = screen.hearing }
        if thinking != screen.thinking { thinking = screen.thinking }
        if muted != screen.muted { muted = screen.muted }
        let ending = screen.ending.map(EndReason.init)
        if self.ending != ending { self.ending = ending }
        if said != screen.said { said = screen.said }
        if spoken != screen.spoken { spoken = screen.spoken }
        if interruptions != Int(screen.interruptions) { interruptions = Int(screen.interruptions) }
        if level != screen.level { level = screen.level }
        for action in actions { act(action) }
    }

    private func act(_ action: VoiceCallAction) {
        switch action {
        case .request(let fields):
            let fields = (try? JSON.parse(fields))?.fields ?? [:]
            settling = Task {
                switch await host.request(fields) {
                case .done(let json): run(call.started(reply: json.serialized(), failure: nil))
                case .failed(let message), .uncertain(let message): run(call.started(reply: nil, failure: message))
                }
            }
        case .open(let kind, let fields):
            let fields = (try? JSON.parse(fields))?.fields ?? [:]
            settling = Task { await open(kind, fields) }
        case .send(let frame):
            if let frame = try? JSON.parse(frame) { host.send(frame) }
        case .provider(let event):
            if let event = (try? JSON.parse(event))?.fields { link?.event(event) }
        case .mute(let on):
            link?.setMuted(on)
        case .tickLink:
            link?.tick(self)
        case .startTicks:
            guard ticks else { return }
            timer = Timer.scheduledTimer(withTimeInterval: Self.tickInterval, repeats: true) { [weak self] _ in
                Task { @MainActor in self?.tick() }
            }
        case .closeLater:
            Task { [weak self] in
                guard let grace = self?.closeGrace else { return }
                try? await Task.sleep(nanoseconds: UInt64(grace * 1e9))
                guard let self else { return }
                run(call.closeGrace())
            }
        case .endLink:
            timer?.invalidate()
            timer = nil
            let link = link
            self.link = nil
            link?.end()
        case .toast(let text, let error):
            host.toast(text, error)
        case .ended:
            timer?.invalidate()
            timer = nil
            host.ended(self)
        case .changed:
            break
        }
    }

    private func open(_ kind: String, _ fields: [String: JSON]) async {
        guard let module = modules.first(where: { $0.kind == kind }) else { return run(call.opened(ok: false)) }
        do {
            let link = try await module.open(fields, events: events())
            if ending != nil {
                link.end()
                return run(call.opened(ok: true))
            }
            self.link = link
            run(call.opened(ok: true))
        } catch {
            run(call.opened(ok: false))
        }
    }

    private func events() -> VoiceTransportEvents {
        VoiceTransportEvents(
            speaking: { [weak self] on in self.map { $0.run($0.call.speaking(on: on)) } },
            interrupted: { [weak self] in self.map { $0.run($0.call.interrupted()) } },
            transcript: { [weak self] owner, text in self.map { $0.run($0.call.transcript(owner: owner, text: text)) } },
            closed: { [weak self] in self.map { $0.run($0.call.closed()) } },
            failed: { [weak self] message in self.map { $0.run($0.call.failed(message: message)) } },
            send: { [weak self] event in self.map { $0.run($0.call.sendProvider(event: JSON.object(event).serialized())) } },
            changed: {})
    }
}

extension JSON {
    /// An object's fields; nil for anything else.
    fileprivate var fields: [String: JSON]? {
        if case .object(let fields) = self { return fields }
        return nil
    }
}
