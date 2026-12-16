import Foundation

/// What voice reads of the chat through the kit (crates/kit/src/voice).
extension ChatState {
    /// The engine this copy reads, for the kit's voice mode.
    public var kitEngine: ChatEngine { engine.engine }

    /// What the server's voice reads of a message: a turn's responses
    /// without its thinking, else its text.
    public func narrationText(_ message: Message) -> String {
        engine.engine.narrationText(topic: message.topic, id: message.id)
    }
}
