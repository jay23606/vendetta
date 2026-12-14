import Foundation

// The server's chat list (docs/app-protocol.md, Chat list) as this device
// moves it for a reorder, and its rows nested for the lists; hiding, search,
// and Mark as Read over it are the shared kit's (`listShown`, `listSearch`,
// `listReadCovers`, `listReadAll`).

extension KitChatList {
    /// No chats yet: before the first snapshot.
    public static let empty = KitChatList(master: nil, sections: [])

    /// Each row with every row beneath it.
    static func blocks(_ rows: ArraySlice<KitListRow>) -> [ArraySlice<KitListRow>] {
        var found: [ArraySlice<KitListRow>] = []
        var start = rows.startIndex
        for index in rows.indices.dropFirst() where rows[index].depth <= rows[start].depth {
            found.append(rows[start..<index])
            start = index
        }
        if !rows.isEmpty { found.append(rows[start...]) }
        return found
    }

    /// With the sibling rows `topics` names, each with every row beneath it,
    /// in that order where they stood, wherever those siblings are listed:
    /// a manual reorder as this device shows it until the server's reply.
    public func reordered(_ topics: [String]) -> KitChatList {
        let wanted = Set(topics)
        func arrange(_ rows: ArraySlice<KitListRow>) -> [KitListRow] {
            let blocks = Self.blocks(rows)
            let moving = Dictionary(
                blocks.filter { wanted.contains($0.first!.topic) }.map { ($0.first!.topic, $0) }, uniquingKeysWith: { first, _ in first })
            var order = topics.filter { moving[$0] != nil }.makeIterator()
            return blocks.flatMap { block -> [KitListRow] in
                let head = block.first!
                let placed = wanted.contains(head.topic) ? order.next().flatMap { moving[$0] } ?? block : block
                return [placed.first!] + arrange(placed.dropFirst())
            }
        }
        var list = self
        for index in list.sections.indices { list.sections[index].rows = arrange(list.sections[index].rows[...]) }
        return list
    }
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
