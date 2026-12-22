import VendettaKit
import SwiftUI

/// A chat's picture filling its place, with `placeholder` until it loads.
struct PictureImage<Placeholder: View>: View {
    let id: String
    @ViewBuilder var placeholder: Placeholder
    /// Pictures are at most about a hundred points across, at three pixels a point.
    static var pixels: Int { 320 }

    var body: some View {
        BlobLoader(blob: Blob(id: id, mime: "image/jpeg", size: 0), thumbnail: Self.pixels) { url, _ in
            if let url, let image = Thumbnails.image(url, pixels: Self.pixels) {
                Image(uiImage: image).resizable().scaledToFill()
            } else {
                // Something to draw while it loads, though the placeholder be empty: with nothing
                // drawn, the loader's task never runs.
                ZStack {
                    Color.clear
                    placeholder
                }
            }
        }
    }
}

/// Something loading: an arc turning in the state's color, at any size.
struct Spinner: View {
    var color: Color = .secondary
    var lineWidth: CGFloat = 2
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var turning = false

    var body: some View {
        Circle()
            .trim(from: 0.12, to: 0.82)
            .stroke(color, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
            .rotationEffect(.degrees(turning ? 360 : 0))
            .animation(.linear(duration: reduceMotion ? 2.4 : 0.9).repeatForever(autoreverses: false), value: turning)
            .onAppear { turning = true }
            .accessibilityLabel("Loading")
    }
}

/// What leads a row, and at its end what goes beneath where one line has no room for both.
struct BesideOrAbove<Start: View, End: View>: View {
    /// Beside the start, the end takes no height of its own.
    var flat = false
    @ViewBuilder var start: Start
    @ViewBuilder var end: End

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 0) {
                start
                Spacer(minLength: 8)
                end.frame(height: flat ? 0 : nil)
            }
            VStack(alignment: .leading, spacing: 0) {
                start
                end
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// Side by side at ordinary text sizes; stacked at accessibility sizes, so words never break.
struct AdaptiveStack<Content: View>: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    var alignment: VerticalAlignment = .center
    var spacing: CGFloat? = nil
    @ViewBuilder var content: Content

    var body: some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: spacing))
            : AnyLayout(HStackLayout(alignment: alignment, spacing: spacing))
        layout { content }
    }
}
