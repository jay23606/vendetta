@testable import VendettaKit

extension KitChatList {
    /// A list as a test writes it, in the server's place: each section's
    /// rows by topic ID, each space before one a level deeper, beneath the
    /// row above; `bands` by topic, else live; `away` gives a top-level row's
    /// "Managed by", `elsewhere` the nested rows marked with their project.
    static func written(
        master: String? = nil, _ sections: [(id: String, title: String, rows: [String])], bands: [String: KitBand] = [:],
        away: [String: String] = [:], elsewhere: Set<String> = []
    ) -> KitChatList {
        KitChatList(
            master: master,
            sections: sections.map { section in
                KitListSection(
                    id: section.id, title: section.title,
                    rows: section.rows.map { line in
                        let topic = line.trimmingCharacters(in: .whitespaces)
                        let depth = UInt32(line.prefix { $0 == " " }.count)
                        return KitListRow(
                            topic: topic, depth: depth, band: bands[topic] ?? .live, managedBy: depth == 0 ? away[topic] : nil,
                            elsewhere: depth > 0 && elsewhere.contains(topic))
                    })
            })
    }

    /// Chats `t0`… over 20 projects `g0`…, as the benchmarks' states hold them.
    static func spread(chats: Int, master: String? = nil) -> KitChatList {
        written(
            master: master,
            (0..<20).map { g in
                ("g\(g)", "project-\(g)", stride(from: g, to: chats, by: 20).map { "t\($0)" }.filter { $0 != master })
            })
    }

    /// The list as the snapshot, `welcome`, and the `list` event carry it.
    var json: JSON {
        var list: [String: JSON] = [
            "sections": .array(sections.map { section in
                [
                    "id": .string(section.id), "title": .string(section.title),
                    "rows": .array(section.rows.map { row in
                        var object: [String: JSON] = [
                            "topic": .string(row.topic), "depth": .number(Double(row.depth)), "band": .string("\(row.band)"),
                        ]
                        if let managedBy = row.managedBy { object["managed_by"] = .string(managedBy) }
                        if row.elsewhere { object["elsewhere"] = true }
                        return .object(object)
                    }),
                ]
            }),
        ]
        if let master { list["master"] = .string(master) }
        return .object(list)
    }
}

extension Tree {
    /// Each section's rows at any depth, by topic ID, each indented a space per level.
    var written: [String] {
        sections.flatMap { section in
            ["# \(section.title)"] + TreeSection.flat(section.rows).map { String(repeating: " ", count: $0.depth) + $0.topic.id }
        }
    }
}
