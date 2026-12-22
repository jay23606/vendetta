import Foundation

// The server's chat list (docs/app-protocol.md, Chat list) nested for the
// lists; hiding, search, once, a reorder's or pin's move, and Mark as read
// over it are the shared kit's (`listView`, `listMoved`, `listPinMoved`,
// `listReadCovers`, `listReadAll`).

extension KitChatList {
    /// No chats yet: before the first snapshot.
    public static let empty = KitChatList(master: nil, sections: [])
}

extension TreeSection {
    /// Rows nested from the list's, each beneath the nearest row above it one
    /// level up; a row whose chat `topic` cannot give goes, with its team.
    static func nested(_ rows: [KitListRow], topic: (String) -> Topic?) -> [TreeRow] {
        var index = 0
        func level(_ depth: UInt32) -> [TreeRow] {
            var found: [TreeRow] = []
            while index < rows.count, rows[index].depth >= depth {
                let row = rows[index]
                index += 1
                let team = level(row.depth + 1)
                guard let chat = topic(row.topic) else { continue }
                found.append(TreeRow(topic: chat, team: team, managedBy: row.managedBy, elsewhere: row.elsewhere, band: row.band))
            }
            return found
        }
        return level(0)
    }
}
