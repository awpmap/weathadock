import AppKit
import UserNotifications
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { ok, e in print("NOTICE-PROBE", ok, e?.localizedDescription ?? ""); fflush(stdout) }
DispatchQueue.main.asyncAfter(deadline: .now() + 10) { exit(0) }
app.run()
