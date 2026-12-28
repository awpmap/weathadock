// An app whose own menus take up most of the menu bar, as those of large programs do. It stays in
// front for the given number of seconds.
import AppKit

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let bar = NSMenu()
for n in 0..<16 {
  let item = NSMenuItem()
  item.submenu = NSMenu(title: "Long menu \(n)")
  item.submenu?.addItem(withTitle: "Item", action: nil, keyEquivalent: "")
  bar.addItem(item)
}
app.mainMenu = bar
DispatchQueue.main.asyncAfter(deadline: .now() + (Double(CommandLine.arguments.last ?? "") ?? 10)) { exit(0) }
DispatchQueue.main.async { app.activate(ignoringOtherApps: true) }
app.run()
