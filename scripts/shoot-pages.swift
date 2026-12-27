// Takes a picture of each page of the app, to check the design by eye.
//
// It starts its own copy of the app with an empty HOME, so your settings and
// History stay as they are, opens each page with its shortcut (Cmd-1 to
// Cmd-0), saves a picture of that window only, and quits the copy it started.
// The app comes to the front: do not type while the script runs.
//
// Needs the Screen Recording and Accessibility permissions for the terminal.
//
// Usage: swift scripts/shoot-pages.swift <app binary> <output folder> <light|dark> [pages] [width] [height] [scroll]
//   pages   the shortcut digits, such as 1370 (default 1234567890, in sidebar order),
//           d for the detail of the first Process, s for Settings (put it last), or
//           w alone for the welcome dialog
//   scroll  points to scroll down before the picture (default 0)
// Example: swift scripts/shoot-pages.swift target/release/chibechi /tmp/shots dark 13 960 640 600

import AppKit
import ApplicationServices
import Foundation

let arguments = CommandLine.arguments
guard arguments.count >= 4, ["light", "dark"].contains(arguments[3]) else {
    print("usage: swift scripts/shoot-pages.swift <app binary> <output folder> <light|dark> [pages] [width] [height] [scroll]")
    exit(2)
}
let output = URL(fileURLWithPath: arguments[2])
let appearance = arguments[3]
let pages = arguments.count > 4 ? arguments[4] : "1234567890"
let width = arguments.count > 5 ? Double(arguments[5]) : nil
let height = arguments.count > 6 ? Double(arguments[6]) : nil
let scroll = arguments.count > 7 ? Int32(arguments[7]) ?? 0 : 0
let keyCodes: [Character: CGKeyCode] = [
    "d": 29, "s": 43, "w": 18, "1": 18, "2": 19, "3": 20, "4": 21, "5": 23, "6": 22, "7": 26, "8": 28, "9": 25, "0": 29,
]

let files = FileManager.default
try files.createDirectory(at: output, withIntermediateDirectories: true)
let home = files.temporaryDirectory.appendingPathComponent("chibechi-shots-\(UUID().uuidString)")
let support = home.appendingPathComponent("Library/Application Support/ChiBeChi")
try files.createDirectory(at: support, withIntermediateDirectories: true)
// No welcome dialog over the pages, and no network request.
try #"{"onboarding_seen":\#(pages != "w"),"check_for_new_versions":false}"#
    .write(to: support.appendingPathComponent("settings.json"), atomically: true, encoding: .utf8)

let app = Process()
app.executableURL = URL(fileURLWithPath: arguments[1])
app.arguments = appearance == "dark"
    ? ["-AppleInterfaceStyle", "Dark"] : ["-NSRequiresAquaSystemAppearance", "YES"]
app.environment = ProcessInfo.processInfo.environment.merging(["HOME": home.path]) { _, new in new }
try app.run()
let pid = app.processIdentifier

func finish(_ code: Int32) -> Never {
    app.terminate()
    app.waitUntilExit()
    try? files.removeItem(at: home)
    exit(code)
}

func window() -> (id: Int, bounds: CGRect)? {
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
    for window in list where window[kCGWindowOwnerPID as String] as? Int32 == pid {
        if let id = window[kCGWindowNumber as String] as? Int,
            let bounds = window[kCGWindowBounds as String] as? NSDictionary,
            let rect = CGRect(dictionaryRepresentation: bounds), rect.height > 100
        {
            return (id, rect)
        }
    }
    return nil
}

for _ in 0..<50 where window() == nil { usleep(200_000) }
guard window() != nil else {
    print("the app opened no window")
    finish(1)
}
// The shortcuts work only in the app that is in front, and gpui draws nothing
// for a covered window.
let element = AXUIElementCreateApplication(pid)
AXUIElementSetAttributeValue(element, kAXFrontmostAttribute as CFString, kCFBooleanTrue)

if let width, let height {
    var windows: CFTypeRef?
    AXUIElementCopyAttributeValue(element, kAXWindowsAttribute as CFString, &windows)
    var size = CGSize(width: width, height: height)
    if let first = (windows as? [AXUIElement])?.first, let value = AXValueCreate(.cgSize, &size) {
        AXUIElementSetAttributeValue(first, kAXSizeAttribute as CFString, value)
    }
}
// Two Samples, so that values that need an earlier one show.
usleep(2_000_000)

func press(_ code: CGKeyCode, _ flags: CGEventFlags = []) {
    for down in [true, false] {
        let key = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)
        key?.flags = flags
        key?.postToPid(pid)
    }
}

for page in pages {
    guard let code = keyCodes[page] else { continue }
    AXUIElementSetAttributeValue(element, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    press(code, .maskCommand)
    usleep(1_500_000)
    if page == "d" {
        // Return opens the detail of a Process, but only the rows of an App.
        press(125)
        usleep(300_000)
        press(36)
        usleep(2_000_000)
    }
    guard let current = window() else { continue }
    if scroll != 0 {
        let event = CGEvent(
            scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: -scroll, wheel2: 0, wheel3: 0)
        event?.location = CGPoint(x: current.bounds.midX + 80, y: current.bounds.midY)
        // To the screen, not to the app: gpui takes no scroll sent to a process.
        event?.post(tap: .cghidEventTap)
        usleep(1_200_000)
    }
    let suffix = scroll == 0 ? "" : "-\(scroll)"
    let file = output.appendingPathComponent("\(appearance)-\(page)\(suffix).png")
    let capture = Process()
    capture.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    capture.arguments = ["-x", "-o", "-l", String(current.id), file.path]
    try capture.run()
    capture.waitUntilExit()
    print(file.path)
}
finish(0)
