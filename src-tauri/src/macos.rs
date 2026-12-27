//! macOS only: the weather in the menu bar, notifications, and settling into Applications.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSCellImagePosition, NSColor, NSImage, NSImageSymbolConfiguration, NSRunningApplication, NSStatusBarButton, NSVariableStatusItemLength};
use objc2_foundation::{NSBundle, NSError, NSString, NSUserDefaults};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use tauri::tray::TrayIcon;
use tauri::AppHandle;
use weathadock_core::bar::Item;

const BUNDLE_ID: &str = "app.weathadock.desktop";
/// The name macOS remembers the item's place in the menu bar under.
const ITEM: &str = "WeathaDock";

// ---------------------------------------------------------------- menu bar

/// Give the item a lasting place in the menu bar, beside the Now Playing (play button) item.
///
/// macOS keeps the place of every named item as a number that grows towards the left, in the
/// settings of the app that owns it; its own items are kept by Control Center. An item without a
/// place goes to the far left, so the first time ours is given the one just right of Now Playing.
/// From then on the place is the person's: they can hold Command and drag it, and macOS remembers.
pub fn place_item(tray: &TrayIcon) {
    let _ = tray.with_inner_tray_icon(|tray| {
        let Some(item) = tray.ns_status_item() else { return };
        let own = NSUserDefaults::standardUserDefaults();
        let key = NSString::from_str(&format!("NSStatusItem Preferred Position {ITEM}"));
        let placed = NSString::from_str("placedBesideNowPlaying");
        if !own.boolForKey(&placed) {
            let system = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&NSString::from_str("com.apple.controlcenter")));
            let playing = system.map_or(0.0, |s| s.doubleForKey(&NSString::from_str("NSStatusItem Preferred Position NowPlaying")));
            // Nothing has been played on this Mac yet: take the place nearest Control Center,
            // which is where Now Playing will turn up, and look again at the next start.
            own.setDouble_forKey(if playing > 1.0 { playing - 0.5 } else { 0.0 }, &key);
            own.setBool_forKey(playing > 1.0, &placed);
            crate::trace(format!("menu bar: Now Playing is at {playing}"));
        }
        item.setAutosaveName(Some(&NSString::from_str(ITEM)));
    });
}

fn draw(button: &NSStatusBarButton, item: &Item) {
    let name = NSString::from_str(item.symbol);
    let mut image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None);
    if let Some(severe) = item.alert {
        // An alert keeps its color; everything else takes the color of the menu bar.
        let color = if severe { NSColor::systemRedColor() } else { NSColor::systemOrangeColor() };
        let config = NSImageSymbolConfiguration::configurationWithHierarchicalColor(&color);
        image = image.and_then(|i| i.imageWithSymbolConfiguration(&config));
    }
    if let Some(image) = &image {
        image.setTemplate(item.alert.is_none());
    }
    button.setImage(image.as_deref());
    button.setImagePosition(NSCellImagePosition::ImageLeading);
    button.setTitle(&NSString::from_str(&item.text));
    button.setAppearsDisabled(item.dim);
}

/// Show `item`. While several places take turns, `turns` holds what each of them shows: the item
/// keeps the width of the widest, so its neighbors stay where they are at every change.
pub fn show_item(tray: &TrayIcon, item: Item, turns: Vec<Item>) {
    let title = item.text.clone();
    let _ = tray.with_inner_tray_icon(move |tray| {
        let (Some(status), Some(mtm)) = (tray.ns_status_item(), MainThreadMarker::new()) else { return };
        let Some(button) = status.button(mtm) else { return };
        let mut widest: f64 = 0.0;
        for turn in &turns {
            draw(&button, turn);
            widest = widest.max(button.fittingSize().width);
        }
        draw(&button, &item);
        crate::trace(format!("menu bar: {:?} {:?} widest={widest} fits={}", item.symbol, item.text, button.fittingSize().width));
        status.setLength(if widest > 0.0 { widest.ceil() } else { NSVariableStatusItemLength });
    });
    // Through the library too, which then fits the area that takes the clicks to the new width.
    let _ = tray.set_title(Some(title));
}

// ---------------------------------------------------------------- notifications

static APP: OnceLock<AppHandle> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WeathaDockNotifications"]
    struct Notifications;

    unsafe impl NSObjectProtocol for Notifications {}

    unsafe impl UNUserNotificationCenterDelegate for Notifications {
        /// Alerts are shown even while the app's own window is in front.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _: &UNUserNotificationCenter, _: &UNNotification, done: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List | UNNotificationPresentationOptions::Sound,));
        }

        /// A click opens the alerts of the place the notification was about.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(&self, _: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &block2::DynBlock<dyn Fn()>) {
            if let Some(app) = APP.get() {
                let zip = response.notification().request().content().threadIdentifier().to_string();
                crate::open_place(app, Some(zip), "alerts");
            }
            done.call(());
        }
    }
);

/// Only an app bundle has a notification center; asking for it from a bare program would crash.
fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

/// Take the clicks on notifications. Call once, on the main thread.
pub fn start_notifications(app: &AppHandle) {
    let (Some(mtm), Some(center)) = (MainThreadMarker::new(), center()) else { return };
    let _ = APP.set(app.clone());
    let delegate: Retained<Notifications> = unsafe { msg_send![mtm.alloc::<Notifications>(), init] };
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // The center keeps only a weak reference, and this one is needed for as long as the app runs.
    std::mem::forget(delegate);
}

/// Ask for permission to notify. macOS asks the person once and remembers the answer.
pub fn ask_to_notify() {
    let Some(center) = center() else { return };
    let done = block2::RcBlock::new(|granted: Bool, error: *mut NSError| {
        let why = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string()).unwrap_or_default();
        crate::trace(format!("notifications allowed: {} {why}", granted.as_bool()));
    });
    center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &done);
}

pub fn notify(id: &str, zip: &str, title: &str, body: &str) {
    let Some(center) = center() else { return };
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setThreadIdentifier(&NSString::from_str(zip));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(id), &content, None);
    center.addNotificationRequest_withCompletionHandler(&request, None);
}

// ---------------------------------------------------------------- the app bundle

/// The .app this program runs from, if it runs from one.
pub fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.ancestors().nth(3)?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

/// Opened from the disk image, or from the hidden read-only copy macOS makes of an app that was
/// not moved out of Downloads. Neither lasts, so the app cannot start at login from there.
fn passing(app: &Path) -> bool {
    app.starts_with("/Volumes") || app.components().any(|c| c.as_os_str() == "AppTranslocation")
}

pub fn is_installed() -> bool {
    bundle().is_some_and(|app| !passing(&app))
}

/// Opened from somewhere that does not last: put a copy in Applications and carry on from there.
/// Returns true when that copy has been started and this one should stop.
pub fn settle_into_applications() -> bool {
    let Some(from) = bundle().filter(|app| passing(app)) else { return false };
    let home = PathBuf::from("/Applications/WeathaDock.app");
    let fresh = PathBuf::from("/Applications/.WeathaDock.new.app");
    // A copy that is already running makes way for this one.
    let me = std::process::id() as i32;
    let others = || NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(BUNDLE_ID)).to_vec().into_iter().filter(|a| a.processIdentifier() != me).collect::<Vec<_>>();
    for other in others() {
        other.terminate();
    }
    for _ in 0..30 {
        if others().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = std::fs::remove_dir_all(&fresh);
    let copied = Command::new("/usr/bin/ditto").args([&from, &fresh]).status().is_ok_and(|s| s.success());
    // The person has just allowed this very app to open; its copy need not ask again.
    let _ = Command::new("/usr/bin/xattr").args(["-dr", "com.apple.quarantine"]).arg(&fresh).status();
    if !copied || replace_app(&home, &fresh).is_err() {
        let _ = std::fs::remove_dir_all(&fresh);
        return false;
    }
    Command::new("/usr/bin/open").arg("-n").arg(&home).status().is_ok_and(|s| s.success())
}

/// Put the app at `fresh` in the place of `home`; if that fails, `home` is left as it was.
pub fn replace_app(home: &Path, fresh: &Path) -> std::io::Result<()> {
    let old = home.with_file_name(".WeathaDock.old.app");
    let _ = std::fs::remove_dir_all(&old);
    let had = home.exists();
    if had {
        std::fs::rename(home, &old)?;
    }
    if let Err(e) = std::fs::rename(fresh, home) {
        if had {
            let _ = std::fs::rename(&old, home);
        }
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// Start the app at `home` once this process has ended.
pub fn relaunch(home: &Path) -> std::io::Result<()> {
    let script = format!("while kill -0 {} 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open \"$0\"", std::process::id());
    Command::new("/bin/sh").arg("-c").arg(script).arg(home).spawn().map(|_| ())
}
