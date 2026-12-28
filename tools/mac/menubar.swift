// Prints where WeathaDock's menu bar item is and fails unless it is directly left of Now Playing.
// With "seen" it is enough that the item is there: in a crowded bar macOS leaves out Now Playing.
// With "click" or "menu" it clicks the item instead, with the left or the right button.
import CoreGraphics
import Foundation

var items: [String: (Double, Double)] = [:]
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
for w in windows where (w["kCGWindowLayer"] as? Int) == 25 {
  guard let b = w["kCGWindowBounds"] as? [String: Double], let name = w["kCGWindowName"] as? String else { continue }
  items[name] = (b["X"] ?? 0, b["Width"] ?? 0)
}
if CommandLine.arguments.last == "seen" {
  print("WeathaDock", items["WeathaDock"].map { "at \($0.0), \($0.1) wide" } ?? "is missing")
  exit(items["WeathaDock"] == nil ? 1 : 0)
}
guard let ours = items["WeathaDock"], let playing = items["NowPlaying"] else {
  print("not found among", items)
  exit(1)
}
if CommandLine.arguments.count > 1 {
  let menu = CommandLine.arguments[1] == "menu"
  let spot = CGPoint(x: ours.0 + ours.1 / 2, y: 12)
  let types: [CGEventType] = menu ? [.rightMouseDown, .rightMouseUp] : [.leftMouseDown, .leftMouseUp]
  for type in types {
    CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: spot, mouseButton: menu ? .right : .left)?.post(tap: .cghidEventTap)
    usleep(80_000)
  }
  exit(0)
}
print("WeathaDock at \(ours.0), \(ours.1) wide; Now Playing at \(playing.0), \(playing.1) wide")
exit(abs(ours.0 + ours.1 - playing.0) < 2 ? 0 : 1)
