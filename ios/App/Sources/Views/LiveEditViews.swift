import SwiftUI
import VendettaKit

/// A running turn's code changes under the response whose tool lines made them: one compact
/// card per file, path and +N −M, opening to the bounded diff lines in the diff page's
/// own line styling, then a link to the turn's full uncommitted changes.
struct LiveEditCards: View {
    let edits: [WireLiveEdit]
    let link: String?
    @State private var opened: Set<String> = []
    @Environment(\.openURL) private var openURL
    @Environment(\.chatScroll) private var scroll

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(edits, id: \.key) { edit in
                ForEach(Array((edit.files ?? []).enumerated()), id: \.offset) { index, file in
                    let id = "\(edit.key)/\(index)"
                    LiveEditCard(file: file, status: edit.status, open: opened.contains(id)) {
                        Haptics.select()
                        scroll?.holdPlace()
                        withAnimation(.quietMotion) {
                            if opened.contains(id) { opened.remove(id) } else { opened.insert(id) }
                        }
                    }
                }
            }
            if let link, let url = URL(string: link) {
                Button {
                    openURL(url)
                } label: {
                    HStack(spacing: 4) {
                        Text("Uncommitted changes")
                        Image(systemName: "chevron.right").font(.system(size: 9, weight: .semibold))
                    }
                    .font(Quiet.Fonts.meta)
                    .foregroundStyle(Quiet.muted)
                    .padding(.top, 2)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("live-edits-link")
            }
        }
        .accessibilityElement(children: .contain)
    }
}

/// One file's change: its header always, its lines once opened.
struct LiveEditCard: View {
    let file: WireEditFile
    let status: WireEditStatus
    let open: Bool
    let toggle: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button(action: toggle) {
                HStack(spacing: 6) {
                    Image(systemName: "square.and.pencil")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(status == .pending ? Quiet.live : Quiet.muted)
                        .frame(width: ToolIcon.side, height: ToolIcon.side)
                    Text(file.path)
                        .font(.system(.footnote, design: .monospaced))
                        .foregroundStyle(status == .failed ? Quiet.muted : Quiet.ink)
                        .lineLimit(1)
                        .truncationMode(.head)
                    Spacer(minLength: 4)
                    switch status {
                    case .pending:
                        HStack(spacing: 4) {
                            Circle().fill(Quiet.live).frame(width: 5, height: 5)
                            Text("Pending")
                        }
                        .font(Quiet.Fonts.meta)
                        .foregroundStyle(Quiet.muted)
                    case .failed: Text("failed").font(Quiet.Fonts.meta).foregroundStyle(Quiet.alarm)
                    case .applied: EmptyView()
                    }
                    Text("+\(file.added)").foregroundStyle(Quiet.live)
                    Text("−\(file.removed)").foregroundStyle(Quiet.alarm)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(Quiet.muted)
                        .rotationEffect(.degrees(open ? 180 : 0))
                }
                .font(.system(size: 11, weight: .medium, design: .monospaced))
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            // On the header itself: a row's own identifier overrides a container's.
            .accessibilityIdentifier("live-edit-card-\(file.path.split(separator: "/").last ?? "")")
            .accessibilityLabel("\(file.path), \(file.added) added, \(file.removed) removed\(status == .applied ? "" : ", \(status.rawValue)")")
            .accessibilityHint(open ? "Hides the lines" : "Shows the lines")
            if open {
                Rectangle().fill(Quiet.rule).frame(height: Quiet.Metrics.hairline)
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(Self.lines(file.lines).enumerated()), id: \.offset) { _, line in
                        switch line {
                        case .hunk(let heading):
                            Text(heading.isEmpty ? "⋯" : heading)
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundStyle(Quiet.faint)
                                .lineLimit(1)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 2)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(lineTint(nil))
                        case .line(let line):
                            Code(line: line)
                                .padding(.leading, 8)
                                .background(lineTint(line.op))
                        }
                    }
                    if file.truncated == true {
                        Text(file.new_file == true ? "Start of the new file" : "Start of the change")
                            .font(Quiet.Fonts.meta)
                            .foregroundStyle(Quiet.faint)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 4)
                    }
                }
            }
        }
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Quiet.paper2.opacity(0.5)))
        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Quiet.rule, lineWidth: Quiet.Metrics.hairline))
        .opacity(status == .failed ? 0.75 : 1)
        .accessibilityElement(children: .contain)
    }

    enum Drawn {
        case hunk(String)
        case line(HunkLine)
    }

    /// The wire's lines (`+`, `-`, space, `@`) as the diff page draws them.
    static func lines(_ lines: [String]) -> [Drawn] {
        lines.enumerated().compactMap { index, line in
            guard let first = line.first else { return .line(HunkLine(index: index, op: .context, text: "")) }
            let rest = String(line.dropFirst())
            switch first {
            case "@": return .hunk(rest.trimmingCharacters(in: .whitespaces))
            case "+": return .line(HunkLine(index: index, op: .added, text: rest))
            case "-": return .line(HunkLine(index: index, op: .removed, text: rest))
            default: return .line(HunkLine(index: index, op: .context, text: rest))
            }
        }
    }
}
