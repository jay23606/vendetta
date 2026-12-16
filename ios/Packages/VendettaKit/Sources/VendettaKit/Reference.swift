import Foundation

/// A reference link to an agent's chat, `vendetta://conversation/HASH`, or to
/// one final reply in it, `…/reply/ANCHOR`: the kit's `Reference`
/// (`crates/kit/src/references.rs`), hash and anchor lowercase.
extension Reference {
    /// A reference by its hash alone; nil unless it is one.
    public static func named(hash: String) -> Reference? { referenceOfParts(hash: hash, anchor: nil) }

    public init?(link: String) {
        guard let reference = referenceParse(link: link) else { return nil }
        self = reference
    }

    public init?(_ url: URL) { self.init(link: url.absoluteString) }

    public var link: String { referenceLink(reference: self) }
}

extension ChatState {
    /// The chat a reference names, as the kit finds it among those held: the
    /// tapped message's `refs` first, then the chat of that conversation, then
    /// any other message's, newest first. Nil when none does; history may
    /// still know it by its hash.
    public func topic(for reference: Reference, linkedFrom refs: [WireRef]? = nil) -> String? {
        engine.engine.referenceTopic(hash: reference.hash, linked: refs.flatMap(encoded))
    }

    /// The message a reference's anchor names in a chat: the newest carrying
    /// it, else a final reply from before anchors whose text gives it.
    public func reply(anchored anchor: String, in topic: String?) -> Message? {
        guard let id = engine.engine.referenceReply(topic: topic, anchor: anchor) else { return nil }
        return messages[Self.key(topic)]?.last { $0.id == id }
    }
}
