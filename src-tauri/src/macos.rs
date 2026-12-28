//! macOS only: the weather in the menu bar, notifications, and settling into Applications.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAttributedStringNSStringDrawing, NSCellImagePosition, NSColor, NSImage, NSImageSymbolConfiguration, NSRunningApplication, NSStatusBarButton, NSVariableStatusItemLength};
use objc2_foundation::{NSArray, NSBundle, NSError, NSString, NSUserDefaults};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use tauri::tray::TrayIcon;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Wry};
use weathadock_core::bar::Item;

const BUNDLE_ID: &str = "app.weathadock.desktop";
/// The name macOS remembers the item's place in the menu bar under.
const ITEM: &str = "WeathaDock";
/// Room between the symbol and the text, and a little to spare.
const ITEM_GAPS: f64 = 8.0;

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

/// Draws `item` and returns the width it needs.
fn draw(button: &NSStatusBarButton, item: &Item) -> f64 {
    let name = NSString::from_str(item.symbol);
    let mut image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None);
    if let Some(severe) = item.alert {
        // An alert keeps its color; everything else takes the color of the menu bar.
        let color = if severe { NSColor::systemRedColor() } else { NSColor::systemOrangeColor() };
        // White mark on a solid triangle: it has to stand out on any wallpaper.
        let config = NSImageSymbolConfiguration::configurationWithPaletteColors(&NSArray::from_retained_slice(&[NSColor::whiteColor(), color]));
        image = image.and_then(|i| i.imageWithSymbolConfiguration(&config));
    }
    if let Some(image) = &image {
        image.setTemplate(item.alert.is_none());
    }
    button.setImage(image.as_deref());
    button.setImagePosition(NSCellImagePosition::ImageLeading);
    // Spaces that do not break: a title that is a hair too wide would wrap and lose its last word.
    button.setTitle(&NSString::from_str(&item.text.replace(' ', "\u{a0}")));
    button.setAppearsDisabled(item.dim);
    // Added up here because the button's own answer depends on the width it has at the moment.
    image.map_or(0.0, |i| i.size().width) + button.attributedTitle().size().width + ITEM_GAPS
}

/// Show `item`. While several places take turns, `turns` holds what each of them shows: the item
/// keeps the width of the widest, so its neighbors stay where they are at every change.
pub fn show_item(tray: &TrayIcon, number: u64, item: Item, turns: Vec<Item>, tooltip: String) {
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    let _ = tray.with_inner_tray_icon(move |tray| {
        // Readings are worked out on several threads: an older one that arrives late is dropped.
        if DRAWN.fetch_max(number, Ordering::Relaxed) > number {
            return;
        }
        let (Some(status), Some(mtm)) = (tray.ns_status_item(), MainThreadMarker::new()) else { return };
        let Some(button) = status.button(mtm) else { return };
        let mut widest: f64 = 0.0;
        for turn in &turns {
            widest = widest.max(draw(&button, turn));
        }
        let needs = draw(&button, &item);
        crate::trace(format!("menu bar: {:?} {:?} needs={needs:.0} widest={widest:.0}", item.symbol, item.text));
        status.setLength(if widest > 0.0 { widest.ceil() } else { NSVariableStatusItemLength });
    });
    // Setting this also makes the library fit the area that takes the clicks to the new width.
    let _ = tray.set_tooltip(Some(tooltip));
}

/// Keyboard shortcuts for the app's windows; macOS takes them from a menu even though an app
/// that lives in the menu bar never shows one. Command-Q closes the window like Command-W: the
/// weather stays in the menu bar until it is told to quit from its own menu or from Settings.
pub fn shortcuts(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let close = |id: &str, keys: &str| MenuItemBuilder::with_id(id, "Close Window").accelerator(keys).build(app);
    let window = SubmenuBuilder::new(app, "WeathaDock").item(&close("close", "Cmd+W")?).item(&close("close-q", "Cmd+Q")?).minimize().build()?;
    let edit = SubmenuBuilder::new(app, "Edit").undo().redo().separator().cut().copy().paste().select_all().build()?;
    MenuBuilder::new(app).item(&window).item(&edit).build()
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

static BLOCKED: AtomicBool = AtomicBool::new(false);

/// The person has told macOS not to show notifications from this app.
pub fn notifications_blocked() -> bool {
    BLOCKED.load(Ordering::Relaxed)
}

/// Ask for permission to notify. macOS asks the person once and remembers the answer.
pub fn ask_to_notify() {
    let Some(center) = center() else { return };
    let done = block2::RcBlock::new(|granted: Bool, error: *mut NSError| {
        let why = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string()).unwrap_or_default();
        crate::trace(format!("notifications allowed: {} {why}", granted.as_bool()));
        check_notifications();
    });
    center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &done);
}

/// Find out whether the person has said no, and tell the windows. This only looks: asking again
/// while macOS still waits for the answer could take its question off the screen.
pub fn check_notifications() {
    let Some(center) = center() else { return };
    let done = block2::RcBlock::new(|settings: NonNull<UNNotificationSettings>| {
        let blocked = unsafe { settings.as_ref() }.authorizationStatus() == UNAuthorizationStatus::Denied;
        crate::trace(format!("notifications blocked: {blocked}"));
        BLOCKED.store(blocked, Ordering::Relaxed);
        if let Some(app) = APP.get() {
            let _ = app.emit("sky:noticesBlocked", blocked);
        }
    });
    center.getNotificationSettingsWithCompletionHandler(&done);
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

const AFTER: &str = "--after";

/// Start the app at `home`, which waits until this process has ended. macOS starts it, not a
/// child of this process: those are stopped together with an app that was opened at login.
pub fn relaunch(home: &Path) -> std::io::Result<()> {
    let started = Command::new("/usr/bin/open").arg("-n").arg(home).args(["--args", AFTER, &std::process::id().to_string()]).status()?;
    if started.success() { Ok(()) } else { Err(std::io::Error::other("open failed")) }
}

/// Started by `relaunch`: let the copy before this one finish first, or this one would take
/// itself for a second copy and stop.
pub fn wait_for_the_one_before() {
    let mut args = std::env::args().skip_while(|a| a != AFTER).skip(1);
    let Some(before) = args.next().filter(|pid| pid.parse::<u32>().is_ok()) else { return };
    for _ in 0..100 {
        let alive = Command::new("/bin/kill").args(["-0", &before]).stderr(std::process::Stdio::null()).status();
        if !alive.is_ok_and(|s| s.success()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
