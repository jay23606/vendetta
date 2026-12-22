import SwiftUI
import UIKit
import VendettaKit

/// What was typed in the forms a link closed, each under its form's name until it opens again
/// or its form is sent. Held while the app runs.
@MainActor
final class FormDrafts {
    /// The forms that stand open, and what each holds now: nil with nothing typed.
    private var open: [UUID: (form: String, draft: () -> Any?)] = [:]
    private var kept: [String: Any] = [:]

    func opened(_ id: UUID, _ form: String, _ draft: @escaping () -> Any?) { open[id] = (form, draft) }

    func closed(_ id: UUID) { open[id] = nil }

    /// Keeps what the open forms hold.
    func keep() {
        for (form, draft) in open.values {
            if let draft = draft() { kept[form] = draft }
        }
    }

    /// What `form` kept, given once.
    func take<Draft>(_ form: String, as: Draft.Type = Draft.self) -> Draft? { kept.removeValue(forKey: form) as? Draft }

    /// `form` was sent.
    func drop(_ form: String) { kept[form] = nil }
}

private struct KeepsDraft: ViewModifier {
    @Environment(AppModel.self) private var model
    let form: String
    let draft: () -> Any?
    @State private var id = UUID()

    func body(content: Content) -> some View {
        content
            .onAppear { model.forms.opened(id, form, draft) }
            // Another form in the same place, as a list's one rename: what it holds is read anew.
            .onChange(of: form) { model.forms.opened(id, form, draft) }
            .onDisappear { model.forms.closed(id) }
    }
}

extension View {
    /// A form whose `draft`, nil with nothing typed, is kept when a link closes it. It takes it back
    /// as it opens (`FormDrafts.take`), and drops it once sent.
    func keepsDraft<Draft>(_ form: String, _ draft: @escaping () -> Draft?) -> some View {
        modifier(KeepsDraft(form: form, draft: draft))
    }
}

extension UIApplication {
    /// The app's own screens a sheet, a dialog or a picture stands over.
    var coveredRoots: [UIViewController] {
        connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow?.rootViewController }
            .filter { $0.presentedViewController != nil }
    }

    /// Whether a sheet, a dialog or a picture stands over the app's own screen.
    var covered: Bool { !coveredRoots.isEmpty }

    /// What stands on top of all of them.
    var topCover: UIViewController? {
        var top = coveredRoots.first?.presentedViewController
        while let next = top?.presentedViewController { top = next }
        return top
    }
}

extension AppModel {
    /// Closes every sheet, dialog and picture that stands over the app's own screen, then runs `then`,
    /// at once when nothing does. Their forms keep what was typed.
    func closeCovers(then run: (() -> Void)? = nil) {
        let covers = UIApplication.shared.coveredRoots.compactMap(\.presentedViewController)
        guard !covers.isEmpty else {
            run?()
            return
        }
        forms.keep()
        searchOpen = false
        inspection = nil
        newAgentAsk = nil
        forwardAsk = nil
        snoozing = nil
        pageViewAsk = nil
        if command != nil { leaveCommand() }
        Self.close(covers)
        Task {
            // One still coming up closes once it stands.
            for _ in 0..<60 {
                let left = covers.filter { $0.presentingViewController != nil }
                if left.isEmpty { break }
                Self.close(left)
                try? await Task.sleep(for: .milliseconds(50))
            }
            run?()
        }
    }

    private static func close(_ covers: [UIViewController]) {
        for cover in covers where !cover.isBeingPresented && !cover.isBeingDismissed {
            cover.presentingViewController?.dismiss(animated: true)
        }
    }
}
