import Foundation

/// How long the owner's voice notes may run: the server's limit once it says
/// one, and when to show the time left.
public enum VoiceLimit {
    /// The limit before the server says one.
    public static let standard = Int(Kit.constants.voiceSeconds)

    /// The seconds left, rounded up, once a minute or less remains; nil before.
    public static func remaining(elapsed: TimeInterval, limit: TimeInterval) -> Int? {
        voiceTimeLeft(elapsed: elapsed, limit: limit).map(Int.init)
    }

    /// The limit a recording takes: the server's last word, else the standard.
    public static func seconds(server: Int?) -> Int {
        Int(voiceLimit(server: server.map(Double.init)))
    }

    /// `0:42 left`, as the recorder shows it.
    public static func label(_ seconds: Int) -> String {
        voiceLeftLabel(seconds: UInt32(max(0, seconds)))
    }
}

/// The owner's voice notes this device keeps until Vendetta accepted them:
/// outside the caches, which the system may clear, so Send again finds them
/// after a failure, bounded to the newest few, kept a week at most.
public enum KeptVoice {
    /// Which kept notes go: all but the newest 20, and any older than a week.
    /// The kit takes them in the order kept, so they go to it by when each was
    /// saved, to the file system's precision, and as given where that ties.
    public static func expired(_ notes: [(id: String, saved: Date)], now: Date) -> [String] {
        let ms = { (date: Date) in Int64((date.timeIntervalSince1970 * 1000).rounded()) }
        let kept = notes.enumerated().sorted { ($0.element.saved, $0.offset) < ($1.element.saved, $1.offset) }
        return keptVoiceExpired(notes: kept.map { KeptVoiceNote(id: $0.element.id, atMs: ms($0.element.saved)) }, nowMs: ms(now))
    }

    /// The blobs of owner voice notes that `events` settled, as `state` has
    /// them once the events are applied: accepted, or given their transcript.
    /// Those need not be kept any more.
    public static func settled(by events: [JSON], in state: ChatState) -> [String] {
        var ids: [String] = []
        for event in events {
            let message: Message?
            switch event["type"].string {
            case "outcome":
                guard let id = event["id"].id, event["outcome"].string == Outcome.accepted.rawValue else { continue }
                message = state.find(event["topic"].string, id: id)
            case "message", "edit":
                message = Message(json: event["message"]).flatMap { state.find($0.topic, id: $0.id) ?? $0 }
            default:
                continue
            }
            guard let message, settled(message) else { continue }
            ids += message.blobs.map(\.id).filter { !$0.hasPrefix("local-") }
        }
        return ids
    }

    /// An owner voice note Vendetta accepted or transcribed.
    public static func settled(_ message: Message) -> Bool {
        message.from == .owner && message.kind == .voice && (message.delivery == .accepted || message.transcript != nil)
    }
}
