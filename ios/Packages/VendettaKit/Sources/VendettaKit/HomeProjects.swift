import Foundation

/// A sandbox project's sandbox as home shows it.
public enum ProjectStatus: String, Equatable, Sendable {
    case running, stopped, unreachable, unavailable, updating

    public var label: String { rawValue }
}

extension Tree {
    /// Each section with how its own group's sandbox is, live.
    /// The server's list holds every project home shows, so none is added.
    public func withStatuses(groups: [String: ProjectGroup]) -> Tree {
        var tree = self
        for index in tree.sections.indices {
            if let group = groups[tree.sections[index].id], group.sharedBy == nil, let sandbox = group.sandbox {
                tree.sections[index].status = ProjectStatus(rawValue: sandbox.state.rawValue)
            }
        }
        return tree
    }
}

extension Listing {
    /// Every project home lists, in the server's order, each with every chat
    /// it has, exited ones included, and how its sandbox is.
    public func home(starting: Set<String> = []) -> Tree {
        tree(exited: true, starting: starting).withStatuses(groups: groups)
    }
}

extension Tree {
    /// Home lists no project but Chats, empty, which is always there.
    public var listsNothing: Bool {
        sections.allSatisfy { $0.title == Kit.constants.chats && $0.rows.isEmpty }
    }
}
