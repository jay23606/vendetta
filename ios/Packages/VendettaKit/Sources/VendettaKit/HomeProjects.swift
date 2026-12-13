import Foundation

/// A sandbox project's sandbox as home shows it: being made, failed to be
/// made, or as it runs.
public enum ProjectStatus: String, Equatable, Sendable {
    case building, failed, running, stopped, unreachable, unavailable, updating, starting

    /// As home shows it: one never finished says so.
    public var label: String { self == .failed ? "not finished" : rawValue }

    public init(project: WireSandboxProject, jobs: Jobs) {
        let job = jobs.latest(.projectCreate, target: project.name).flatMap { $0.person == nil ? $0 : nil }
        // Made again on a new image: neither unfinished nor unavailable while it lasts.
        if project.updating(jobs: jobs, person: nil) {
            self = .updating
            return
        }
        switch project.state {
        // The job's own end is trusted over a list read before the sandbox linked:
        // done is running, not building, until the list catches up.
        // With no create running it was never finished: it failed, or a restart
        // cut it off (the worker finishes those itself); never building for good.
        case .absent:
            switch job?.state {
            case .running: self = .building
            case .done: self = .running
            default: self = .failed
            }
        case _ where job?.state == .running: self = .building
        case .running: self = .running
        case .stopped: self = .stopped
        case .unreachable: self = .unreachable
        case .unavailable: self = .unavailable
        case .updating: self = .updating
        case .starting: self = .starting
        }
    }
}

extension Tree {
    /// Each section with how its sandbox is, by the section's title: its own
    /// group's sandbox, live, else the sandbox projects' list and their jobs.
    /// The server's list holds every project home shows, so none is added.
    public func withStatuses(_ sandboxes: [WireSandboxProject], jobs: Jobs, groups: [String: ProjectGroup]) -> Tree {
        var tree = self
        for index in tree.sections.indices {
            let section = tree.sections[index]
            if let group = groups[section.id], group.sharedBy == nil, let sandbox = group.sandbox {
                tree.sections[index].status = ProjectStatus(rawValue: sandbox.state.rawValue)
            } else if let project = sandboxes.first(where: { $0.name == section.title }) {
                tree.sections[index].status = ProjectStatus(project: project, jobs: jobs)
            }
        }
        return tree
    }
}

extension Listing {
    /// Every project home lists, in the server's order, each with every chat
    /// it has, exited ones included, and how its sandbox is.
    public func home(sandboxes: [WireSandboxProject], jobs: Jobs, starting: Set<String> = []) -> Tree {
        tree(exited: true, starting: starting).withStatuses(sandboxes, jobs: jobs, groups: groups)
    }
}

extension Tree {
    /// Home lists no project but Chats, empty, which is always there.
    public var listsNothing: Bool {
        sections.allSatisfy { $0.title == Kit.constants.chats && $0.rows.isEmpty }
    }
}

extension Jobs {
    /// Whose sandbox projects to reread: each project job that started or
    /// ended since `before`, by its person (nil for one's own).
    public func changedProjects(since before: Jobs) -> [String?] {
        let kinds: Set<WireJobKind> = [.projectCreate, .projectRemove, .sandboxRecreate, .sandboxesUpdate]
        let was = Dictionary(before.all.map { ($0.id, $0.state) }, uniquingKeysWith: { first, _ in first })
        var seen: [String?] = []
        for job in all where kinds.contains(job.kind) && was[job.id] != job.state && !seen.contains(job.person) {
            seen.append(job.person)
        }
        return seen
    }
}
