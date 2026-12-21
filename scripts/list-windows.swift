// Lists the on-screen windows of one running app: owner, title and bounds.
// Needs no Screen Recording permission (window titles may show as "-").
//
// Usage: swift scripts/list-windows.swift <process name>
// Example: start `cargo run -p chibechi`, then `swift scripts/list-windows.swift chibechi`.
// Prints nothing when the app has no window on screen.

import CoreGraphics
import Foundation

guard CommandLine.arguments.count == 2 else {
    print("usage: swift scripts/list-windows.swift <process name>")
    exit(2)
}
let owner = CommandLine.arguments[1]
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
for window in windows where window[kCGWindowOwnerName as String] as? String == owner {
    let title = window[kCGWindowName as String] as? String ?? "-"
    let bounds = window[kCGWindowBounds as String] as? [String: Any] ?? [:]
    let width = bounds["Width"] ?? "?"
    let height = bounds["Height"] ?? "?"
    print("\(owner)  title: \(title)  size: \(width)x\(height)")
}
