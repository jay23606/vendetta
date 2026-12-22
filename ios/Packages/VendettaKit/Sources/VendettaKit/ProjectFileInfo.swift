import Foundation

/// What a project's vendetta.toml needs from the owner, most pressing first,
/// as a project row tags it.
public enum FileNeed: String, Equatable, Sendable {
    /// It checks and waits for the owner to trust its project.
    case trust
    /// It doesn't check.
    case invalid
    /// Trusted, with agents or schedules added since that wait for approval.
    case approval

    /// The row's tag, as the web client words it.
    public var tag: String { fileNeedWords(need: rawValue).first ?? "" }

    /// What VoiceOver reads for the tag.
    public var spoken: String { fileNeedWords(need: rawValue).last ?? "" }
}

extension ProjectFile {
    /// What this file needs from the owner; nil when nothing.
    public var need: FileNeed? { view?.need.flatMap(FileNeed.init(rawValue:)) }

    /// Its state on one line, as the folded section shows it.
    public var stateLine: String { view?.stateLine ?? state.label }
}

extension ProjectFiles {
    /// The most pressing need among a project's files: trust first, then a broken file, then approvals.
    public func need(project: String) -> FileNeed? {
        filesMostPressing(needs: files(in: project).compactMap(\.need?.rawValue)).flatMap(FileNeed.init(rawValue:))
    }
}

/// A five-field cron in words for the common patterns ("Daily at 10:30",
/// "Every 15 minutes"), others as "On cron", in the web client's words.
public enum CronWords {
    public static func describe(_ cron: String) -> String { cronWords(cron: cron) }
}

extension WireFileSchedule {
    /// When it runs in words, with the raw timing: "Daily at 10:30, Europe/Athens (30 10 * * *)".
    /// A cron without a timezone runs in UTC.
    public var when: String { words.when }

    /// Whom it prompts: a declared agent, or a provider's new or reused agent.
    public var target: String { words.target }
}
