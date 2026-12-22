import AVFoundation
import VendettaKit
import SwiftUI
import VisionKit

struct PairingView: View {
    @Environment(AppModel.self) private var model
    @State private var scanning = false
    @State private var server = ""
    @State private var code = ""
    @State private var connecting = false
    /// The server field, under "Another server…"; it stands on its own when this
    /// device has paired with none, since a code alone names no server.
    @State private var otherServer = false

    private var showServer: Bool { otherServer || model.server == nil }

    /// A pasted link carries its server; a bare code takes the typed one, or this device's last.
    private var entered: PairingLink? {
        PairingLink.entered(code: code, server: showServer ? server : "", last: model.server)
    }

    var body: some View {
        NavigationStack {
            Form {
                Group {
                    Section {
                        VStack(spacing: 12) {
                            Image(systemName: "rectangle.connected.to.line.below")
                                .font(.system(size: 40, weight: .light))
                                .foregroundStyle(Quiet.ink2)
                                .symbolEffect(.pulse, isActive: connecting)
                            Text("Pair with Vendetta")
                                .screenTitle()
                                .lineLimit(1)
                                .minimumScaleFactor(0.7)
                            // Most who pair were given a code; the command is for whoever set Vendetta up.
                            Text("Ask whoever set up Vendetta for you for a pairing link or code.")
                                .secondLine()
                                .multilineTextAlignment(.center)
                        }
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                        .listRowBackground(Color.clear)
                    }
                    Section {
                        Button {
                            scanning = true
                        } label: {
                            Label("Scan pairing code", systemImage: "qrcode.viewfinder")
                        }
                        .disabled(!DataScannerViewController.isSupported)
                        .accessibilityIdentifier("scan")
                        DisclosureGroup {
                            Text("On the computer running Vendetta, run `vendetta app pair`, then scan the code.")
                                .secondLine()
                        } label: {
                            Label("Set it up yourself", systemImage: "terminal")
                        }
                        .accessibilityIdentifier("pair-yourself")
                    }
                    Section(label: "Or enter it") {
                        TextField("Pairing code or link", text: $code)
                            .textInputAutocapitalization(.characters)
                            .autocorrectionDisabled()
                            .font(.body.monospaced())
                            .accessibilityIdentifier("code")
                        if let last = model.server {
                            DisclosureGroup(isExpanded: $otherServer) {
                                serverField
                            } label: {
                                // On the label alone: on the group it would name the field inside too.
                                Text("Another server… (now \(last.host() ?? ""))")
                                    .foregroundStyle(Quiet.muted)
                                    .accessibilityIdentifier("another-server")
                            }
                        } else {
                            serverField
                        }
                    }
                    Section {
                        // The row itself is the button: one inside it would be cut by the group's round corners.
                        let ready = entered != nil && !connecting
                        Button { pair(entered) } label: {
                            Text(connecting ? "Pairing…" : "Pair")
                                .font(.body.weight(.semibold))
                                .foregroundStyle(ready ? Quiet.paper : Quiet.muted)
                                .frame(maxWidth: .infinity)
                        }
                        .disabled(!ready)
                        .listRowBackground(ready ? Quiet.ink : Quiet.paper2)
                        .accessibilityIdentifier("pair")
                    }
                    if let error = model.pairingError {
                        Section {
                            Label(error, systemImage: "exclamationmark.triangle")
                                .foregroundStyle(Quiet.alarmInk)
                        }
                    }
                }
                .quietFormRows()
            }
            .quietForm()
            .toolbar(.hidden, for: .navigationBar)
            .sheet(isPresented: $scanning) {
                ScannerSheet { text in
                    scanning = false
                    pair(PairingLink(text))
                }
                .ignoresSafeArea()
            }
            .onChange(of: model.pairingError) { _, error in
                if error != nil {
                    connecting = false
                    Haptics.error()
                }
            }
        }
    }

    private var serverField: some View {
        TextField("Server, e.g. vendetta.tailnet.ts.net", text: $server)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .keyboardType(.URL)
            .textContentType(.URL)
            .accessibilityIdentifier("server")
    }

    private func pair(_ link: PairingLink?) {
        guard let link else {
            model.pairingError = "That isn't a Vendetta pairing code."
            return
        }
        connecting = true
        model.pair(link, deviceName: UIDevice.current.name)
    }
}

struct ScannerSheet: UIViewControllerRepresentable {
    var found: (String) -> Void

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.qr])], qualityLevel: .balanced,
            isHighlightingEnabled: true)
        scanner.delegate = context.coordinator
        try? scanner.startScanning()
        return scanner
    }

    func updateUIViewController(_ controller: DataScannerViewController, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(found: found) }

    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let found: (String) -> Void
        var done = false

        init(found: @escaping (String) -> Void) { self.found = found }

        func dataScanner(_ scanner: DataScannerViewController, didAdd items: [RecognizedItem], allItems: [RecognizedItem]) {
            for item in items {
                if case .barcode(let code) = item, let value = code.payloadStringValue,
                    PairingLink(value) != nil, !done
                {
                    done = true
                    scanner.stopScanning()
                    Haptics.success()
                    found(value)
                }
            }
        }
    }
}
