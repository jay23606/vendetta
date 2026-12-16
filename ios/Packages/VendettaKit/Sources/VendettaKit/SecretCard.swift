import Foundation

extension WireSecretCard {
    /// What the card says (the kit's `secret_card`): who asks for what, how
    /// long a yes lasts, how it ended, each agent's or manager's text under
    /// one text rule (`secretIsolated`, `secretPlain`). Asked of the kit once
    /// per card as it changes; views read the kept answer.
    public var words: SecretCardWords { SecretWordsCache.shared.words(self) }
}

/// The words of the cards seen last: a view's body reads them without a kit call.
final class SecretWordsCache: @unchecked Sendable {
    static let shared = SecretWordsCache()
    private let lock = NSLock()
    private var kept: [(card: WireSecretCard, harnesses: String, words: SecretCardWords)] = []
    private static let limit = 32

    func words(_ card: WireSecretCard) -> SecretCardWords {
        let harnesses = KnownHarnesses.json
        if let hit = lock.withLock({ kept.first { $0.card == card && $0.harnesses == harnesses }?.words }) { return hit }
        let json = (try? JSONEncoder().encode(card)).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
        let words =
            secretCardWords(card: json, harnesses: harnesses)
            ?? SecretCardWords(
                agent: "“\(secretIsolated(text: card.requester.name))”", verb: "", what: "a secret", provider: "Secret",
                requester: "", items: [], save: nil, vaults: [], decidedVault: nil, origin: nil, askLabel: nil, wordsLabel: nil, reason: nil,
                command: nil, changes: [], alwaysTitle: "", alwaysMessage: "", outcome: nil)
        lock.withLock {
            kept.removeAll { $0.card.request == card.request }
            kept.insert((card, harnesses, words), at: 0)
            if kept.count > Self.limit { kept.removeLast() }
        }
        return words
    }

    private var left: (expires: Int64, minute: Int64, text: String)?

    /// How long an open card waits, asked of the kit only when the minute it shows changes.
    func left(_ expiresMs: Int64, now: Date) -> String {
        let ms = expiresMs - Int64(now.timeIntervalSince1970 * 1000)
        let minute = ms > 0 ? (ms + 59_999) / 60_000 : 0
        if let left = lock.withLock({ left }), left.expires == expiresMs, left.minute == minute { return left.text }
        let text = secretTimeLeft(expiresMs: expiresMs, nowMs: expiresMs - ms)
        lock.withLock { left = (expiresMs, minute, text) }
        return text
    }
}

extension WireSecretCard {
    /// How long it stays open, as of `now`.
    public func left(now: Date) -> String { SecretWordsCache.shared.left(expires_ms, now: now) }
}
