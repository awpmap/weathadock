//! macOS only: the weather in the menu bar, notifications, and settling into Applications.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSAttributedStringNSStringDrawing, NSBezierPath, NSCellImagePosition, NSColor, NSFont, NSFontAttributeName,
    NSFontWeightMedium, NSFontWeightRegular, NSFontWeightSemibold, NSForegroundColorAttributeName, NSImage, NSImageCacheMode, NSImageSymbolConfiguration, NSRunningApplication,
    NSScreen, NSStatusBarButton, NSStatusItem, NSVariableStatusItemLength, NSWindow, NSWindowButton, NSWindowDidChangeOcclusionStateNotification, NSWindowOcclusionState, NSWorkspace,
    NSWorkspaceDidActivateApplicationNotification,
};
use objc2_foundation::{NSArray, NSAttributedString, NSBundle, NSDictionary, NSError, NSNotification, NSNotificationCenter, NSNumber, NSPoint, NSRect, NSSize, NSString, NSUserDefaults};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use tauri::tray::TrayIcon;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Wry};
use weathadock_core::bar::{hours_in, Alert, Hour, Item};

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
/// place goes to the far left, so the first time ours is given the one just left of Now Playing.
/// From then on the place is the person's: they can hold Command and drag it, and macOS remembers.
pub fn place_item(tray: &TrayIcon) {
    let _ = tray.with_inner_tray_icon(|tray| {
        let Some(item) = tray.ns_status_item() else { return };
        let own = NSUserDefaults::standardUserDefaults();
        let key = NSString::from_str(&format!("NSStatusItem Preferred Position {ITEM}"));
        let placed = NSString::from_str("placedLeftOfNowPlaying");
        if !own.boolForKey(&placed) {
            let system = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&NSString::from_str("com.apple.controlcenter")));
            let playing = system.map_or(0.0, |s| s.doubleForKey(&NSString::from_str("NSStatusItem Preferred Position NowPlaying")));
            // Nothing has been played on this Mac yet: Now Playing will turn up nearest Control
            // Center, so any place is left of it. Look again at the next start.
            if playing > 1.0 {
                own.setDouble_forKey(playing + 0.5, &key);
                own.setBool_forKey(true, &placed);
            }
            crate::trace(format!("menu bar: Now Playing is at {playing}"));
        }
        item.setAutosaveName(Some(&NSString::from_str(ITEM)));
    });
}

/// Draws the bare reading of `item` and returns the width it needs.
fn draw(button: &NSStatusBarButton, item: &Item) -> f64 {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(item.symbol), None);
    if let Some(image) = &image {
        image.setTemplate(true);
    }
    button.setImage(image.as_deref());
    button.setImagePosition(NSCellImagePosition::ImageLeading);
    // Spaces that do not break: a title that is a hair too wide would wrap and lose its last word.
    button.setTitle(&NSString::from_str(&item.text.replace(' ', "\u{a0}")));
    button.setAppearsDisabled(item.dim);
    // Added up here because the button's own answer depends on the width it has at the moment.
    image.map_or(0.0, |i| i.size().width) + button.attributedTitle().size().width + ITEM_GAPS
}

/// Height of the drawing with the hours; the menu bar itself is 24 points or more.
const STRIP_HEIGHT: f64 = 22.0;
/// Room between a symbol and its text, on either side of the line, and between two hours.
const SYMBOL_GAP: f64 = 3.0;
const LINE_GAP: f64 = 8.0;
const HOUR_GAP: f64 = 7.0;
/// What `MOST` and `SHOWN` hold when there is no room for the words: the reading stands alone, with
/// the name of an alert; and when that is too wide as well, with its badge.
const BARE: i64 = -1;
const LEAST: i64 = -2;
/// Height of the lower edge of each of two lines. They take all of the picture's height, so that
/// both can be ten points.
const UPPER: f64 = 10.1;
const LOWER: f64 = -0.4;

/// How much is said besides the reading, from everything to next to nothing.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Words {
    All,
    /// Without the conditions and the high and low.
    Message,
    /// The name of an alert.
    Name,
    /// The badge of an alert.
    Badge,
}

fn words(text: &str, font: &NSFont, color: &NSColor) -> Retained<NSAttributedString> {
    let keys = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    let looks: [&AnyObject; 2] = [font, color];
    let looks = NSDictionary::from_slices(&keys, &looks);
    unsafe { NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &NSString::from_str(text), Some(&looks)) }
}

fn painted(symbol: &str, size: f64, colors: &[Retained<NSColor>]) -> Option<Retained<NSImage>> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), None)?;
    let shape = NSImageSymbolConfiguration::configurationWithPointSize_weight(size, unsafe { NSFontWeightRegular });
    let paint = NSImageSymbolConfiguration::configurationWithPaletteColors(&NSArray::from_retained_slice(colors));
    image.imageWithSymbolConfiguration(&shape.configurationByApplyingConfiguration(&paint))
}

/// A symbol and what stands beside it, ready to be measured or drawn.
struct Part {
    symbol: Option<Retained<NSImage>>,
    /// Lines of text with the height of their lower edge.
    lines: Vec<(Retained<NSAttributedString>, f64)>,
}

impl Part {
    /// The conditions, and today's high and low.
    fn words(lines: &[String], ink: &Retained<NSColor>) -> Part {
        let font = |size, weight| NSFont::monospacedDigitSystemFontOfSize_weight(size, weight);
        let (strong, plain) = unsafe { (NSFontWeightSemibold, NSFontWeightMedium) };
        let lines = match lines {
            [one] => {
                let text = words(one, &font(11.0, plain), ink);
                let low = (STRIP_HEIGHT - text.size().height) / 2.0;
                vec![(text, low)]
            }
            [top, below, ..] => vec![(words(top, &font(10.0, strong), ink), UPPER), (words(below, &font(10.0, plain), ink), LOWER)],
            [] => Vec::new(),
        };
        Part { symbol: None, lines }
    }

    /// When rain or snow starts or stops.
    fn hint(symbol: &str, text: &str, ink: &Retained<NSColor>) -> Part {
        let text = words(text, &NSFont::monospacedDigitSystemFontOfSize_weight(11.0, unsafe { NSFontWeightMedium }), ink);
        let low = (STRIP_HEIGHT - text.size().height) / 2.0;
        Part { symbol: painted(symbol, 11.0, std::slice::from_ref(ink)), lines: vec![(text, low)] }
    }

    /// The present reading.
    fn reading(item: &Item, ink: &Retained<NSColor>) -> Part {
        // macOS draws its own text in the bar a little heavier than the same font looks in a picture.
        let font = NSFont::systemFontOfSize_weight(NSFont::menuBarFontOfSize(0.0).pointSize(), unsafe { NSFontWeightMedium });
        let text = words(&item.text, &font, ink);
        let low = (STRIP_HEIGHT - text.size().height) / 2.0;
        Part { symbol: painted(item.symbol, 14.0, std::slice::from_ref(ink)), lines: vec![(text, low)] }
    }

    /// An alert: a white mark on a solid triangle, which stands out on any wallpaper, and its name
    /// over what it expects and until when.
    fn alert(alert: &Alert, said: Words, ink: &Retained<NSColor>) -> Part {
        let color = if alert.severe() { NSColor::systemRedColor() } else { NSColor::systemOrangeColor() };
        let mut part = match said {
            _ if alert.badge => Part::words(&[], ink),
            Words::Badge => Part::words(&[], ink),
            Words::Name => Part::words(&[alert.lead.clone()], ink),
            _ => {
                let more = if alert.more > 0 { format!(" +{}", alert.more) } else { String::new() };
                let lines = [alert.lead.clone() + &more, alert.sub.clone()];
                Part::words(if alert.sub.is_empty() { &lines[..1] } else { &lines }, ink)
            }
        };
        part.symbol = painted("exclamationmark.triangle.fill", 13.0, &[NSColor::whiteColor(), color]);
        part
    }

    /// An hour: its temperature over the time.
    fn hour(hour: &Hour, ink: &Retained<NSColor>) -> Part {
        let (temp, time) = unsafe { (NSFont::monospacedDigitSystemFontOfSize_weight(10.0, NSFontWeightSemibold), NSFont::systemFontOfSize_weight(10.0, NSFontWeightMedium)) };
        Part {
            symbol: painted(hour.symbol, 11.0, std::slice::from_ref(ink)),
            lines: vec![(words(&hour.temp, &temp, ink), UPPER), (words(&hour.label, &time, ink), LOWER)],
        }
    }

    fn symbol_width(&self) -> f64 {
        let gap = if self.lines.is_empty() { 0.0 } else { SYMBOL_GAP };
        self.symbol.as_ref().map_or(0.0, |s| s.size().width + gap)
    }

    fn width(&self) -> f64 {
        self.symbol_width() + self.lines.iter().map(|(text, _)| text.size().width).fold(0.0, f64::max)
    }

    fn draw(&self, x: f64) {
        if let Some(symbol) = &self.symbol {
            let size = symbol.size();
            symbol.drawInRect(NSRect::new(NSPoint::new(x, (STRIP_HEIGHT - size.height) / 2.0), size));
        }
        for (text, low) in &self.lines {
            text.drawAtPoint(NSPoint::new(x + self.symbol_width(), *low));
        }
    }
}

fn line(x: f64, ink: &NSColor) {
    ink.colorWithAlphaComponent(0.35).setFill();
    NSBezierPath::fillRect(NSRect::new(NSPoint::new(x.floor(), 4.0), NSSize::new(1.0, STRIP_HEIGHT - 8.0)));
}

/// What stands before the hours: the reading, and as much as `said` allows of the words chosen in
/// Settings, an alert, and the timing of rain. Each part comes with its distance from the start and
/// whether a line goes before it.
fn lead(item: &Item, said: Words, ink: &Retained<NSColor>) -> (Vec<(Part, f64, bool)>, f64) {
    let reading = Part::reading(item, ink);
    let mut width = reading.width();
    let mut parts = vec![(reading, 0.0, false)];
    let mut add = |part: Part, after_line: bool| {
        let x = width + if after_line { 2.0 * LINE_GAP } else { LINE_GAP };
        width = x + part.width();
        parts.push((part, x, after_line));
    };
    if said == Words::All && !item.lines.is_empty() {
        add(Part::words(&item.lines, ink), false);
    }
    if let Some(alert) = &item.alert {
        add(Part::alert(alert, said, ink), false);
    }
    if let (Words::All | Words::Message, Some((symbol, text))) = (said, &item.hint) {
        // An alert's badge and the message after it belong together.
        add(Part::hint(symbol, text, ink), item.alert.is_none());
    }
    (parts, width)
}

/// The reading with its words, a thin line, and the hours that follow, as one picture. `before`
/// and `cell` are the room kept for what stands before the hours and for each hour, so that
/// nothing moves when the places take turns.
fn strip(item: &Item, said: Words, before: f64, cell: f64, picks: &[usize]) -> Retained<NSImage> {
    let count = picks.len();
    let hours = if count == 0 { 0.0 } else { 2.0 * LINE_GAP + cell * count as f64 - HOUR_GAP };
    let width = (before + hours).ceil();
    let plain = item.alert.is_none();
    let shown: Vec<Hour> = picks.iter().filter_map(|i| item.hours.get(*i).cloned()).collect();
    let mut spoken = vec![item.text.clone()];
    if said == Words::All {
        spoken.extend(item.lines.iter().cloned());
    }
    spoken.extend(item.alert.iter().flat_map(|a| [a.lead.clone(), a.sub.clone()]).filter(|s| !s.is_empty()));
    spoken.extend(item.hint.iter().map(|h| h.1.clone()));
    spoken.extend(shown.iter().map(|h| format!("{} {}", h.label, h.temp)));
    let drawn = item.clone();
    let handler = block2::RcBlock::new(move |_: NSRect| {
        // macOS colors a picture without colors of its own to suit the menu bar. One with an alert
        // has to do that itself, for the bar it is being drawn on.
        let dark = !plain && unsafe {
            let names = NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]);
            NSAppearance::currentDrawingAppearance().bestMatchFromAppearancesWithNames(&names).is_some_and(|n| *n == *NSAppearanceNameDarkAqua)
        };
        let ink = if dark { NSColor::whiteColor() } else { NSColor::blackColor() };
        for (part, x, after_line) in lead(&drawn, said, &ink).0 {
            if after_line {
                line(x - LINE_GAP, &ink);
            }
            part.draw(x);
        }
        if count > 0 {
            line(before + LINE_GAP, &ink);
        }
        for (i, hour) in shown.iter().enumerate() {
            Part::hour(hour, &ink).draw(before + 2.0 * LINE_GAP + cell * i as f64);
        }
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(width, STRIP_HEIGHT), false, &handler);
    image.setTemplate(plain);
    if !plain {
        image.setCacheMode(NSImageCacheMode::Never); // drawn afresh whenever the bar turns light or dark
    }
    image.setAccessibilityDescription(Some(&NSString::from_str(&spoken.join(", "))));
    image
}

/// The width the item may take. macOS leaves an item out altogether when the menus of the app in
/// front and the other items leave no room for it, so on a small screen there are fewer hours.
fn room(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm).iter().map(|s| s.frame().size.width * if s.safeAreaInsets().top > 0.0 { 0.2 } else { 0.36 }).fold(f64::INFINITY, f64::min)
}

/// Draws `item` with its words and hours and returns the width, or nothing if it is a bare reading.
fn draw_strip(button: &NSStatusBarButton, item: &Item, turns: &[Item], mtm: MainThreadMarker) -> Option<f64> {
    let ink = NSColor::blackColor();
    let all = || turns.iter().chain([item]);
    let widest = |said: Words| all().map(|i| lead(i, said, &ink).1).fold(0.0, f64::max).ceil();
    let room = room(mtm);
    let said = match MOST.get() {
        LEAST => Words::Badge,
        BARE => Words::Name,
        _ => [Words::All, Words::Message, Words::Name].into_iter().find(|w| widest(*w) <= room).unwrap_or(Words::Badge),
    };
    let before = widest(said);
    let cell = all().flat_map(|i| &i.hours).map(|h| Part::hour(h, &ink).width()).fold(0.0, f64::max).ceil() + HOUR_GAP;
    let fits = ((room - before - 2.0 * LINE_GAP) / cell).max(0.0) as usize;
    let picks = hours_in(fits.min(MOST.get().max(0) as usize), all().map(|i| i.hours.len()).max().unwrap_or(0));
    let count = picks.len();
    let words = matches!(said, Words::All | Words::Message) && all().any(|i| said == Words::All && !i.lines.is_empty() || i.alert.is_some() || i.hint.is_some());
    let named = said == Words::Name && all().any(|i| i.alert.as_ref().is_some_and(|a| !a.badge));
    SHOWN.set(if count > 0 || words { count as i64 } else if named { BARE } else { LEAST });
    if count == 0 && !words && all().all(|i| i.alert.is_none()) {
        return None;
    }
    let image = strip(item, said, before, cell, &picks);
    button.setTitle(&NSString::new());
    button.setImage(Some(&image));
    button.setImagePosition(NSCellImagePosition::ImageOnly);
    button.setAppearsDisabled(item.dim);
    crate::trace(format!("menu bar: {count} hours, words={words} ({said:?}) before={before} cell={cell}"));
    Some(image.size().width + ITEM_GAPS)
}

thread_local! {
    // Used on the main thread only.
    /// What the item shows: the reading, and those of the places that take turns.
    static READING: RefCell<Option<(Item, Vec<Item>)>> = const { RefCell::new(None) };
    /// How many hours the app in front leaves room for, and how many are drawn; or `BARE` or `LEAST`.
    static MOST: Cell<i64> = const { Cell::new(i64::MAX) };
    static SHOWN: Cell<i64> = const { Cell::new(LEAST) };
    /// Fewer hours did not help; wait for something to change.
    static GAVE_UP: Cell<bool> = const { Cell::new(false) };
    /// The app in front, and what was found to fit beside the menus of the apps so far.
    static FRONT: RefCell<String> = const { RefCell::new(String::new()) };
    static FITS: RefCell<HashMap<String, (i64, Instant)>> = RefCell::new(HashMap::new());
}
/// How long to go by what fitted beside an app's menus before trying all the hours again.
const FITS_FOR: Duration = Duration::from_secs(30 * 60);

/// The app whose menus are in the menu bar.
fn front() -> String {
    NSWorkspace::sharedWorkspace().frontmostApplication().and_then(|a| a.bundleIdentifier()).map(|b| b.to_string()).unwrap_or_default()
}

/// macOS takes an item out of the menu bar when the menus of the app in front need its room. The
/// weather is there to be seen always, so it then gives up hours, and at last the words, until it is
/// back.
pub fn watch_room(app: &AppHandle) {
    let Some(tray) = app.tray_by_id("main") else { return };
    FRONT.set(front());
    let handle = app.clone();
    let _ = tray.with_inner_tray_icon(move |tray| {
        let window = tray.ns_status_item().zip(MainThreadMarker::new()).and_then(|(s, mtm)| s.button(mtm)?.window());
        let Some(window) = window else { return };
        let app = handle.clone();
        let covered = block2::RcBlock::new(move |_: NonNull<NSNotification>| {
            GAVE_UP.set(false);
            check_room(&app);
        });
        let app = handle.clone();
        let switched = block2::RcBlock::new(move |_: NonNull<NSNotification>| {
            let front = front();
            let fits = FITS.with_borrow(|f| f.get(&front).filter(|(_, at)| at.elapsed() < FITS_FOR).map(|(n, _)| *n)).unwrap_or(i64::MAX);
            FRONT.set(front);
            GAVE_UP.set(false);
            if MOST.replace(fits) != fits {
                redraw(&app);
            }
            check_room(&app);
        });
        unsafe {
            // Both observers stay for as long as the app runs.
            let _ = NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(Some(NSWindowDidChangeOcclusionStateNotification), Some(&window), None, &covered);
            let _ = NSWorkspace::sharedWorkspace().notificationCenter().addObserverForName_object_queue_usingBlock(Some(NSWorkspaceDidActivateApplicationNotification), None, None, &switched);
        }
    });
}

/// Once the menu bar has settled, see whether the item is still there; if not, drop two hours, or
/// the words when no hour is left, and look again.
fn check_room(app: &AppHandle) {
    static WAITING: AtomicBool = AtomicBool::new(false);
    if WAITING.swap(true, Ordering::Relaxed) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            WAITING.store(false, Ordering::Relaxed);
            if GAVE_UP.get() || !left_out(&handle) {
                return;
            }
            let count = SHOWN.get();
            if count == LEAST {
                // It was not the width: the screen is asleep or locked, or there is no room at all.
                // Be ready with all of them for when the menu bar can be seen again.
                crate::trace("menu bar: not visible even with the reading alone".into());
                GAVE_UP.set(true);
                MOST.set(i64::MAX);
                FITS.with_borrow_mut(|f| f.remove(&FRONT.with_borrow(|f| f.clone())));
                redraw(&handle);
                return;
            }
            let fewer = if count > 0 { (count - 2).max(0) } else { count - 1 };
            crate::trace(format!("menu bar: no room for {count} hours beside {}", FRONT.with_borrow(|f| f.clone())));
            MOST.set(fewer);
            FITS.with_borrow_mut(|f| f.insert(FRONT.with_borrow(|f| f.clone()), (fewer, Instant::now())));
            redraw(&handle);
            check_room(&handle);
        });
    });
}

/// The item is missing from a menu bar that is itself on the screen (it is not in full screen).
fn left_out(app: &AppHandle) -> bool {
    use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
    let seen = app.tray_by_id("main").and_then(|tray| {
        tray.with_inner_tray_icon(|tray| {
            let window = tray.ns_status_item()?.button(MainThreadMarker::new()?)?.window()?;
            Some(window.occlusionState().contains(NSWindowOcclusionState::Visible))
        }).ok().flatten()
    });
    if seen != Some(false) {
        return false;
    }
    const STATUS_ITEMS: i64 = 25; // the window level of everything at the right of the menu bar
    let Some(windows) = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly, 0) else { return false };
    // A CFArray of CFDictionary is an NSArray of NSDictionary.
    let windows: &NSArray<NSDictionary<NSString, AnyObject>> = unsafe { &*(&raw const *windows).cast() };
    let layer = NSString::from_str("kCGWindowLayer");
    windows.iter().any(|w| w.objectForKey(&layer).and_then(|l| l.downcast::<NSNumber>().ok()).is_some_and(|n| n.as_i64() == STATUS_ITEMS))
}

/// Draw the last reading again, with the hours there is room for now.
fn redraw(app: &AppHandle) {
    let Some(tray) = app.tray_by_id("main") else { return };
    let _ = tray.with_inner_tray_icon(|tray| {
        let (Some(status), Some(mtm)) = (tray.ns_status_item(), MainThreadMarker::new()) else { return };
        render(&status, mtm);
    });
    refit(&tray);
}

/// Setting the tooltip makes the library fit the area that takes the clicks to the item's width.
fn refit(tray: &TrayIcon) {
    let tooltip = TOOLTIP.lock().unwrap().clone();
    let _ = tray.set_tooltip(Some(tooltip));
}
static TOOLTIP: Mutex<String> = Mutex::new(String::new());

/// Show `item`. While several places take turns, `turns` holds what each of them shows: the item
/// keeps the width of the widest, so its neighbors stay where they are at every change.
pub fn show_item(tray: &TrayIcon, number: u64, item: Item, turns: Vec<Item>, tooltip: String) {
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    let drawn = tray.with_inner_tray_icon(move |tray| {
        // Readings are worked out on several threads: an older one that arrives late is dropped.
        if DRAWN.fetch_max(number, Ordering::Relaxed) > number {
            return false;
        }
        let (Some(status), Some(mtm)) = (tray.ns_status_item(), MainThreadMarker::new()) else { return false };
        // What is there already is not drawn again.
        let reading = Some((item, turns));
        if READING.with_borrow(|shown| *shown == reading) {
            return false;
        }
        READING.set(reading);
        render(&status, mtm);
        true
    });
    let told = std::mem::replace(&mut *TOOLTIP.lock().unwrap(), tooltip.clone()) == tooltip;
    if !drawn.unwrap_or(false) && told {
        return;
    }
    refit(tray);
    // An item that never had room, such as at the start, does not report any change.
    check_room(tray.app_handle());
}

fn render(status: &NSStatusItem, mtm: MainThreadMarker) {
    let Some(button) = status.button(mtm) else { return };
    READING.with_borrow(|reading| {
        let Some((item, turns)) = reading else { return };
        if let Some(width) = draw_strip(&button, item, turns, mtm) {
            crate::trace(format!("menu bar: {:?} {:?} width={width:.0}", item.symbol, item.text));
            status.setLength(width);
            return;
        }
        let mut widest: f64 = 0.0;
        for turn in turns {
            widest = widest.max(draw(&button, turn));
        }
        let needs = draw(&button, item);
        crate::trace(format!("menu bar: {:?} {:?} needs={needs:.0} widest={widest:.0}", item.symbol, item.text));
        status.setLength(if widest > 0.0 { widest.ceil() } else { NSVariableStatusItemLength });
    });
}

/// A panel without the close, minimize and zoom buttons, which still has the system's round corners.
pub fn hide_window_buttons(window: &tauri::WebviewWindow) {
    let w = window.clone();
    let _ = window.run_on_main_thread(move || {
        let Ok(raw) = w.ns_window() else { return };
        let window: &NSWindow = unsafe { &*raw.cast() };
        for kind in [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton] {
            if let Some(button) = window.standardWindowButton(kind) {
                button.setHidden(true);
            }
        }
    });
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

        /// A click opens the place the notification was about.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(&self, _: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &block2::DynBlock<dyn Fn()>) {
            if let Some(app) = APP.get() {
                let request = response.notification().request();
                crate::notice_clicked(app, &request.identifier().to_string(), &request.content().threadIdentifier().to_string());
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
