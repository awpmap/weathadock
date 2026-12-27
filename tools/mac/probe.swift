import AppKit
let args = CommandLine.arguments
let name = args[1]
if args.count > 2, let v = Double(args[2]) { UserDefaults.standard.set(v, forKey: "NSStatusItem Preferred Position \(name)") }
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
item.autosaveName = name
item.button!.image = NSImage(systemSymbolName: "cloud.sun.fill", accessibilityDescription: nil)
item.button!.imagePosition = .imageLeading
item.button!.title = "72° \(name)"
DispatchQueue.main.asyncAfter(deadline: .now() + 3) {
  print(name, "frame", item.button!.window!.frame, "pref", UserDefaults.standard.object(forKey: "NSStatusItem Preferred Position \(name)") ?? "nil", "screen", NSScreen.main!.frame)
  let cc = UserDefaults(suiteName: "com.apple.controlcenter")!
  print("  cc keys via UserDefaults:", cc.dictionaryRepresentation().filter { $0.key.contains("Preferred") })
  let l = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
  for w in l where (w["kCGWindowLayer"] as! Int) == 25 { let b = w["kCGWindowBounds"] as! [String: Any]; print("  win", w["kCGWindowOwnerName"] ?? "", w["kCGWindowName"] ?? "-", b["X"]!, b["Width"]!) }
  fflush(stdout)
}
DispatchQueue.main.asyncAfter(deadline: .now() + 14) { exit(0) }
app.run()
