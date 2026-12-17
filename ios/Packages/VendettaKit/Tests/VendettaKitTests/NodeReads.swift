@testable import VendettaKit

// Single nodes read as a page reads them: through `UiRead`, which reads nodes by the kit
// in one call. A node written without its kind is read as the kind named.

func readNode(_ node: JSON, as kind: String) -> UiRead {
    var fields = node.object ?? [:]
    if fields["kind"] == nil { fields["kind"] = .string(kind) }
    return UiRead(.object(fields))
}

func readMeter(_ node: JSON) -> UiMeter { readNode(node, as: "meter").meter ?? UiMeter(kit: .null) }

func readSparkline(_ node: JSON) -> UiSparkline { readNode(node, as: "sparkline").sparkline ?? UiSparkline(kit: .null) }

func readTable(_ node: JSON, narrow: Bool = false) -> UiTable {
    let read = readNode(node, as: "table")
    return (narrow ? read.narrowTable : read.table) ?? UiTable(kit: .null)
}

func readToggleRow(_ node: JSON) -> UiToggleRow { readNode(node, as: "toggle_row").toggleRow ?? .empty }

func readActions(_ node: JSON) -> [UiNodeAction] { readNode(node, as: "row").actions }

func readPreview(_ node: JSON) -> UiPagePreview? { UiRead(node).preview }
