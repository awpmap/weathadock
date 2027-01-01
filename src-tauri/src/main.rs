#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! WeathaDock: a transparent desktop weather widget with tray and taskbar presence.
//! This file owns the windows, tray, settings, refresh schedule and desktop/taskbar switching.

#[cfg(target_os = "macos")]
mod macos;
mod net;
mod updater;
#[cfg(windows)]
mod win32;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::menu::{CheckMenuItemBuilder, Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry};
use tauri_plugin_autostart::ManagerExt as _;
use weathadock_core::dock;
use weathadock_core::{bar, settings, weather};

use net::{chrono_now_ms as now_ms, Net};
use updater::Updater;

const APP_NAME: &str = "WeathaDock";
/// On a Mac the weather lives in the menu bar: there is no desktop widget and no taskbar pill.
const MAC: bool = cfg!(target_os = "macos");
const COVERED_AT: f64 = 0.35; // the widget counts as covered when this share of it is hidden
const TICK: Duration = Duration::from_millis(500);
const BRIDGE: &str = include_str!("bridge.js");
/// WebView2 switches, identical for every window (they share one browser process). The first
/// group is Tauri's own default; the rest trims processes and background work a widget does not need.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,msEdgeTranslate,OptimizationHints,Translate,MediaRouter \
--in-process-gpu --disable-extensions --disable-component-update --disable-background-networking --no-pings --disable-sync --disable-breakpad";
const TRAY_PLAIN: &[u8] = include_bytes!("../../build/tray.png");
const SECTIONS: [&str; 6] = ["overview", "hourly", "daily", "alerts", "widget", "settings"];
/// Between forecast refreshes the alerts alone are asked for this often.
const ALERTS_EVERY_MS: i64 = 2 * 60_000;

struct Shared {
    dir: PathBuf,
    settings: Mutex<Value>,
    weather: Mutex<Value>,
    /// zip -> last good state, for instant location switching and instant startup.
    cache: Mutex<HashMap<String, Value>>,
    refresh_lock: tokio::sync::Mutex<()>,
    /// One writer at a time for settings.json.
    settings_file: Mutex<()>,
    /// When the forecast and the alerts were last asked for.
    last_attempt: Mutex<i64>,
    last_alert_check: Mutex<i64>,
    /// Why the last forecast refresh failed, and whether the person had asked for that refresh
    /// (then it is reported at once). `None` after a refresh that worked.
    failure: Mutex<Option<(String, bool)>>,
    /// The last refresh brought only one of the two services, so the next one comes sooner.
    partial: AtomicBool,
    /// window label -> accumulated drag position (physical px)
    drags: Mutex<HashMap<String, (f64, f64)>>,
    /// window label -> intended size (physical px)
    sizes: Mutex<HashMap<String, (u32, u32)>>,
    tray_number: Mutex<Option<Vec<u8>>>,
    /// What the menu bar or the taskbar strip shows now: the place's zip, and what was sent.
    bar: Mutex<(Option<String>, Value)>,
    /// zip -> the refreshes of the places that take turns there besides the selected one.
    others: Mutex<HashMap<String, Other>>,
    others_lock: tokio::sync::Mutex<()>,
    /// One change at a time to the record of announced alerts.
    announcing: Mutex<()>,
    /// When rain or snow was last announced for a place (by zip).
    rain_told: Mutex<HashMap<String, i64>>,
    /// Room for the docked taskbar strip in logical px (0 when it cannot dock), and whether the taskbar is light.
    dock: Mutex<(u32, bool)>,
    /// Where the pill goes, and the number of the look that found it.
    spot: Mutex<Option<(u64, Spot)>>,
    /// Where the docked strip has settled on the taskbar.
    dock_home: Mutex<Option<dock::Home>>,
    pending_section: Mutex<Option<String>>,
    quick: Mutex<Quick>,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    covered: Mutex<Covered>,
    quitting: AtomicBool,
    /// When the app started: at login the network is often not up yet, so a first failure
    /// in the first two minutes is still "loading", not "unavailable".
    started: std::time::Instant,
}

/// When a place that takes turns was last asked about, and why that failed if it did.
#[derive(Default, Clone)]
struct Other {
    tried: i64,
    alerts_tried: i64,
    failure: Option<String>,
}

#[derive(Default)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
struct Covered {
    covered: bool,
    votes: u8,
    desktop_was_foreground: bool,
    fullscreen: bool,
}

// ---------------------------------------------------------------- settings

fn shared(app: &AppHandle) -> tauri::State<'_, Shared> {
    app.state::<Shared>()
}
fn setting(app: &AppHandle, key: &str) -> Value {
    shared(app).settings.lock().unwrap()[key].clone()
}
fn flag(app: &AppHandle, key: &str) -> bool {
    setting(app, key).as_bool().unwrap_or(false)
}
fn settings_snapshot(app: &AppHandle) -> Value {
    shared(app).settings.lock().unwrap().clone()
}
/// The weather is docked on the taskbar instead of sitting on the desktop.
fn docked(app: &AppHandle) -> bool {
    setting(app, "placement") == "taskbar"
}

/// The desktop widget is switched on and not replaced by the taskbar dock.
fn widget_enabled(app: &AppHandle) -> bool {
    !MAC && flag(app, "showWidget") && !docked(app)
}

fn active_location(app: &AppHandle) -> Option<Value> {
    settings::active_location(&shared(app).settings.lock().unwrap())
}
fn active_zip(app: &AppHandle) -> Option<String> {
    settings::active_zip(&shared(app).settings.lock().unwrap())
}

/// Apply changes to the stored settings and write them to disk. One writer at a time, and the
/// file is only ever replaced by a complete copy that has reached the disk, so neither two
/// changes at once nor a crash or power cut can leave half a file behind.
fn store(app: &AppHandle, change: impl FnOnce(&mut Value)) {
    let st = shared(app);
    let _writer = st.settings_file.lock().unwrap();
    let text = {
        let mut data = st.settings.lock().unwrap();
        change(&mut data);
        serde_json::to_string_pretty(&*data).unwrap_or_default()
    };
    if text.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(&st.dir);
    let _ = write_whole(&st.dir.join("settings.json"), &text);
}

/// Write `text` beside `path`, make sure it is on the disk, then swap it into place.
fn write_whole(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

/// Read the settings without ever losing them: a file that is busy is tried again, and a
/// damaged one is set aside (never overwritten with defaults) while the copy kept from the last
/// good start takes its place.
fn load_settings(dir: &PathBuf, roaming: Option<PathBuf>) -> Value {
    use std::io::ErrorKind::NotFound;
    let (path, backup) = (dir.join("settings.json"), dir.join("settings.backup.json"));
    let parse = |text: String| serde_json::from_str::<Value>(&text).ok().filter(Value::is_object);
    let read = |p: PathBuf| std::fs::read_to_string(p).ok().and_then(parse);
    let mut text = std::fs::read_to_string(&path).map_err(|e| e.kind());
    for _ in 0..4 {
        if !matches!(text, Err(kind) if kind != NotFound) {
            break;
        }
        // Another program (a backup, a sync tool, a virus scanner) has it open: wait a moment.
        std::thread::sleep(Duration::from_millis(150));
        text = std::fs::read_to_string(&path).map_err(|e| e.kind());
    }
    let stored = match text.map(parse) {
        Ok(Some(good)) => {
            let _ = std::fs::copy(&path, &backup);
            Some(good)
        }
        Ok(None) => {
            let _ = std::fs::rename(&path, dir.join("settings.damaged.json"));
            read(backup)
        }
        // First start here. Versions 1.0.x (built on Electron) kept their settings in %APPDATA%\WeathaDock.
        Err(NotFound) => roaming.and_then(|r| read(r.join("WeathaDock").join("settings.json"))),
        Err(_) => read(backup),
    };
    settings::load(stored)
}

fn glass(app: &AppHandle) -> String {
    match setting(app, "glass").as_str() {
        Some("clear") => "clear",
        Some("frosted") if cfg!(windows) => "frosted",
        _ => "none",
    }
    .to_string()
}

// ---------------------------------------------------------------- weather

fn save_cache(app: &AppHandle) {
    let st = shared(app);
    let text = serde_json::to_string(&*st.cache.lock().unwrap()).unwrap_or_default();
    let _ = write_whole(&st.dir.join("forecast-cache.json"), &text);
}

fn updated_ms(state: &Value) -> Option<i64> {
    state["updatedAt"].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp_millis())
}

fn refresh_ms(app: &AppHandle) -> i64 {
    setting(app, "refreshMinutes").as_i64().unwrap_or(10) * 60_000
}

/// Forecasts from the last run, so the app has something to show the moment it starts. A day
/// old at most: what is shown is brought up to the present before it reaches a window.
fn load_cache(dir: &PathBuf, data: &Value) -> HashMap<String, Value> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = std::fs::read_to_string(dir.join("forecast-cache.json")).ok().and_then(|t| serde_json::from_str(&t).ok()) else {
        return out;
    };
    let known: Vec<&str> = data["locations"].as_array().into_iter().flatten().filter_map(|l| l["zip"].as_str()).collect();
    for (zip, state) in map {
        let age = updated_ms(&state).map(|at| now_ms() - at);
        // Only states this version can bring up to the present are kept for longer than an hour.
        let limit = if state["utcOffset"].is_number() { 24 } else { 1 } * 3_600_000;
        if known.contains(&zip.as_str()) && state["status"] == "ok" && age.is_some_and(|a| (0..limit).contains(&a)) {
            out.insert(zip, state);
        }
    }
    out
}

/// What the windows should show right now: the forecast last fetched for the selected place,
/// brought up to the present, with a note once a failed refresh starts to matter.
fn compose(app: &AppHandle) -> Value {
    let Some(loc) = active_location(app) else { return weather::empty_state("loading", None, None) };
    let failure = shared(app).failure.lock().unwrap().clone();
    compose_for(app, &loc, failure)
}

fn compose_for(app: &AppHandle, loc: &Value, failure: Option<(String, bool)>) -> Value {
    let st = shared(app);
    let base = st.cache.lock().unwrap().get(loc["zip"].as_str().unwrap_or("")).cloned();
    let Some(base) = base else {
        // Nothing to show yet. A failure the person asked about is reported at once; an automatic
        // one in the first two minutes (network still coming up at login) keeps "Loading".
        let settling = st.started.elapsed() < std::time::Duration::from_secs(120);
        let report = failure.as_ref().filter(|(_, asked)| *asked || !settling);
        return weather::empty_state(if report.is_some() { "error" } else { "loading" }, report.map(|f| f.0.as_str()), Some(loc));
    };
    let now = now_ms();
    let mut shown = weather::advance(&base, now).unwrap_or(base);
    if let Some((message, asked)) = failure {
        // A refresh the person asked for reports its failure at once. Automatic ones stay quiet
        // while the forecast on screen is still recent: a short outage is nobody's concern.
        if asked || now - updated_ms(&shown).unwrap_or(0) >= 2 * refresh_ms(app) {
            shown["stale"] = json!(true);
            shown["error"] = json!(message);
        }
    }
    shown
}

/// Work out what to show and tell the windows when it differs from what they have.
fn present(app: &AppHandle) {
    let next = compose(app);
    let st = shared(app);
    let changed = {
        let mut shown = st.weather.lock().unwrap();
        let changed = *shown != next;
        if changed {
            *shown = next;
        }
        changed
    };
    if changed {
        publish(app);
    }
    present_bar(app);
}

/// The places that take turns in the menu bar or on the taskbar (none unless two are chosen).
fn rotating(app: &AppHandle) -> Vec<Value> {
    bar::rotation(&shared(app).settings.lock().unwrap())
}

/// The weather of a place that takes turns, as `compose` gives it for the selected one.
fn compose_turn(app: &AppHandle, loc: &Value) -> Value {
    let zip = loc["zip"].as_str().unwrap_or("");
    if active_zip(app).as_deref() == Some(zip) {
        return compose(app);
    }
    let failure = shared(app).others.lock().unwrap().get(zip).and_then(|o| o.failure.clone()).map(|message| (message, false));
    compose_for(app, loc, failure)
}

/// Work out whose turn it is and what the menu bar or the taskbar strip says about it, and pass
/// it on when it differs from what is there.
fn present_bar(app: &AppHandle) {
    let places = rotating(app);
    // While a warning that strikes within minutes is in effect somewhere, only that place has a turn.
    let urgent: Vec<Value> = {
        let st = shared(app);
        let cache = st.cache.lock().unwrap();
        places.iter().filter(|l| l["zip"].as_str().and_then(|zip| cache.get(zip)).is_some_and(|s| bar::urgent(s, now_ms()))).cloned().collect()
    };
    let turns = if urgent.is_empty() { &places } else { &urgent };
    let (loc, label) = match turns.get(bar::turn(turns.len(), now_ms())) {
        Some(loc) => (Some(loc.clone()), Some(bar::label(loc, &places))),
        None => (active_location(app), None),
    };
    let state = loc.as_ref().map_or_else(|| compose(app), |l| compose_turn(app, l));
    let settings = settings_snapshot(app);
    let mut show = settings["taskbar"].clone();
    if !MAC && settings["placement"] != "taskbar" {
        // The pill by the tray icons has no settings of its own.
        show = json!({ "condition": true, "highLow": true, "hint": true });
    }
    let strip = bar::strip(&state, &show, now_ms()).to_json();
    #[allow(unused_mut)]
    let mut next = json!({ "label": label, "state": state, "strip": strip });
    #[cfg(target_os = "macos")]
    {
        next["show"] = show.clone(); // a change of the setting alone has to be drawn as well
    }
    #[cfg(target_os = "macos")]
    let number;
    {
        let st = shared(app);
        let mut shown = st.bar.lock().unwrap();
        shown.0 = loc.as_ref().and_then(|l| l["zip"].as_str()).map(String::from);
        // On a Mac the width kept for the others can change too, so there every pass counts.
        if shown.1 == next && !(MAC && label.is_some()) {
            return;
        }
        shown.1 = next.clone();
        #[cfg(target_os = "macos")]
        {
            static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            number = COUNT.fetch_add(1, Ordering::Relaxed);
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(tray) = app.tray_by_id("main") {
        let turns = places.iter().map(|l| bar::item(&compose_turn(app, l), Some(&bar::label(l, &places)), &show, now_ms())).collect();
        macos::show_item(&tray, number, bar::item(&next["state"], label.as_deref(), &show, now_ms()), turns, tray_tooltip(app));
    }
    let _ = app.emit("sky:bar", next);
}

/// Change places in the menu bar or on the taskbar when a turn is over.
fn start_turns(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let left = bar::TURN_MS - now_ms().rem_euclid(bar::TURN_MS);
            tokio::time::sleep(Duration::from_millis(left as u64 + 20)).await;
            if !rotating(&app).is_empty() {
                present_bar(&app);
            }
        }
    });
}

/// Keep the places that take turns up to date besides the selected one, on the same schedule:
/// the forecast at the chosen interval, a minute after a failure, and the alerts in between.
async fn refresh_others(app: &AppHandle, asked: bool) {
    let st = shared(app);
    let Ok(_guard) = st.others_lock.try_lock() else { return };
    for loc in rotating(app) {
        let Some(zip) = loc["zip"].as_str().map(String::from) else { continue };
        if active_zip(app).as_ref() == Some(&zip) {
            continue; // refreshed on its own
        }
        let base = st.cache.lock().unwrap().get(&zip).cloned();
        let mut last = st.others.lock().unwrap().get(&zip).cloned().unwrap_or_default();
        let now = now_ms();
        // A forecast from when this place was the selected one counts as well.
        let had = last.tried.max(base.as_ref().and_then(updated_ms).unwrap_or(0));
        let wait = if last.failure.is_some() { 60_000 } else { refresh_ms(app) };
        let due = |since: i64, wait: i64| !(0..wait).contains(&(now - since));
        let next = if asked || base.is_none() && last.failure.is_none() || due(had, wait) {
            last.tried = now;
            last.alerts_tried = now;
            let previous = base.unwrap_or(Value::Null);
            match app.state::<Net>().fetch_weather(&loc, &previous).await {
                Ok(next) => {
                    last.failure = None;
                    Some(next)
                }
                Err(message) => {
                    last.failure = Some(message);
                    None
                }
            }
        } else if let Some(base) = base.filter(|_| due(last.alerts_tried, ALERTS_EVERY_MS)) {
            last.alerts_tried = now;
            app.state::<Net>().fetch_alerts(&loc).await.map(|features| weather::with_alerts(&base, &features, now_ms()))
        } else {
            continue;
        };
        st.others.lock().unwrap().insert(zip.clone(), last);
        // Meanwhile the place may have been removed, or selected and refreshed on its own.
        if !rotating(app).iter().any(|l| l["zip"] == zip.as_str()) || active_zip(app).as_ref() == Some(&zip) {
            continue;
        }
        if let Some(next) = next {
            st.cache.lock().unwrap().insert(zip, next.clone());
            save_cache(app);
            notify_alerts(app, &loc, &next);
        }
        present_bar(app);
    }
}

fn spawn_refresh_others(app: &AppHandle, asked: bool) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { refresh_others(&app, asked).await });
}

fn publish(app: &AppHandle) {
    let state = shared(app).weather.lock().unwrap().clone();
    let _ = app.emit("sky:state", state);
    update_tray(app);
}

fn publish_settings(app: &AppHandle) {
    let data = settings_snapshot(app);
    let _ = app.emit("sky:settings", settings::public_settings(&data));
    let _ = app.emit("sky:locations", settings::public_locations(&data));
    update_tray(app);
}

/// Fetch the forecast for the selected place. `asked` says the person asked for it: a failure
/// is then reported at once. Automatic refreshes first try again quietly, because right after
/// sleep or sign-in the network is often a few seconds behind.
async fn refresh(app: &AppHandle, asked: bool) {
    let st = shared(app);
    let _guard = match st.refresh_lock.try_lock() {
        Ok(g) => g,
        Err(_) => {
            // Another refresh is running. Wait for it, and fetch again unless it has just
            // brought the forecast for the place that is selected now.
            let g = st.refresh_lock.lock().await;
            let fetched = active_zip(app).and_then(|zip| st.cache.lock().unwrap().get(&zip).and_then(updated_ms));
            if fetched.is_some_and(|at| (0..30_000).contains(&(now_ms() - at))) {
                return;
            }
            g
        }
    };
    let Some(loc) = active_location(app) else { return };
    let zip = loc["zip"].as_str().unwrap_or("").to_string();
    let selected = || active_zip(app).as_deref() == Some(zip.as_str());
    let started = std::time::Instant::now();
    let mut result = Err(String::new());
    for pause in [0, 5, 15] {
        if pause > 0 {
            if asked || !selected() || started.elapsed() > Duration::from_secs(30) {
                break;
            }
            tokio::time::sleep(Duration::from_secs(pause)).await;
        }
        *st.last_attempt.lock().unwrap() = now_ms();
        let previous = st.cache.lock().unwrap().get(&zip).cloned().unwrap_or(Value::Null);
        result = app.state::<Net>().fetch_weather(&loc, &previous).await;
        if result.is_ok() {
            break;
        }
    }
    match result {
        Ok(next) => {
            st.cache.lock().unwrap().insert(zip.clone(), next.clone());
            save_cache(app);
            if !selected() {
                return; // the person switched places while this was loading
            }
            st.partial.store(next["sources"]["nws"] != true || next["sources"]["openMeteo"] != true, Ordering::Relaxed);
            if next["alertsAt"] == next["updatedAt"] {
                *st.last_alert_check.lock().unwrap() = now_ms();
            }
            *st.failure.lock().unwrap() = None;
            notify_alerts(app, &loc, &next);
        }
        Err(message) => {
            if !selected() {
                return;
            }
            let mut failure = st.failure.lock().unwrap();
            let asked = asked || failure.as_ref().is_some_and(|f| f.1);
            *failure = Some((message, asked));
        }
    }
    present(app);
}

fn spawn_refresh(app: &AppHandle, asked: bool) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { refresh(&app, asked).await });
}

/// Between forecast refreshes, ask for the alerts alone: a warning should not have to wait
/// for the next refresh, which can be half an hour away.
async fn check_alerts(app: &AppHandle, loc: &Value) {
    let st = shared(app);
    // A refresh asks for the alerts too, and must not be overtaken by this smaller answer.
    let Ok(_guard) = st.refresh_lock.try_lock() else { return };
    *st.last_alert_check.lock().unwrap() = now_ms();
    let Some(features) = app.state::<Net>().fetch_alerts(loc).await else { return };
    let Some(zip) = loc["zip"].as_str().filter(|zip| active_zip(app).as_deref() == Some(*zip)) else { return };
    let (next, news) = {
        let mut cache = st.cache.lock().unwrap();
        let Some(base) = cache.get(zip) else { return };
        let next = weather::with_alerts(base, &features, now_ms());
        let news = next["alerts"] != base["alerts"];
        cache.insert(zip.to_string(), next.clone());
        (next, news)
    };
    if news {
        save_cache(app);
        notify_alerts(app, loc, &next);
    }
    present(app);
}

/// Every 20 seconds: keep what is shown in step with the clock, refresh the forecast on the
/// chosen interval (sooner after a failure or a partial answer, and promptly after sleep), and
/// ask for the alerts in between.
fn start_scheduler(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            let Some(loc) = active_location(&app) else { continue };
            present(&app);
            notify_rain(&app);
            let st = shared(&app);
            let failed = st.failure.lock().unwrap().is_some();
            let wait = if failed {
                60_000
            } else if st.partial.load(Ordering::Relaxed) {
                120_000
            } else {
                refresh_ms(&app)
            };
            let now = now_ms();
            let since_refresh = now - *st.last_attempt.lock().unwrap();
            let since_alerts = now - *st.last_alert_check.lock().unwrap();
            // A negative wait means the PC clock was set back: that must not stop the refreshes.
            if !(0..wait).contains(&since_refresh) {
                refresh(&app, false).await;
            } else if !(0..ALERTS_EVERY_MS).contains(&since_alerts) {
                check_alerts(&app, &loc).await;
            }
            refresh_others(&app, false).await;
        }
    });
}

/// Show a notification. `id` names it, and a click opens the place `zip`: on its alerts, or on the
/// hours ahead for one about rain.
fn notify(app: &AppHandle, id: &str, zip: &str, title: &str, body: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        macos::notify(id, zip, title, body);
    }
    #[cfg(windows)]
    {
        use tauri_winrt_notification::Toast;
        let (handle, id, zip) = (app.clone(), id.to_string(), zip.to_string());
        let toast = Toast::new(&app.config().identifier).title(title).text1(body).on_activated(move |_| {
            notice_clicked(&handle, &id, &zip);
            Ok(())
        });
        if let Err(e) = toast.show() {
            trace(format!("notification not shown: {e}"));
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = (app, id, zip, title, body);
}

/// A click on a notification.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn notice_clicked(app: &AppHandle, id: &str, zip: &str) {
    open_place(app, Some(zip.to_string()), if id.starts_with(RAIN_ID) { "hourly" } else { "alerts" });
}

/// What the ids of the notifications about rain start with.
const RAIN_ID: &str = "rain-";

/// Whether these are the person's quiet hours.
fn quiet(app: &AppHandle) -> bool {
    use chrono::Timelike as _;
    settings::quiet_at(&settings_snapshot(app), chrono::Local::now().hour())
}

/// Announce rain or snow about to start at a place being shown, if the person asked for that.
fn notify_rain(app: &AppHandle) {
    if !flag(app, "rainNotices") || quiet(app) {
        return;
    }
    let st = shared(app);
    let mut places = rotating(app);
    if let Some(here) = active_location(app).filter(|l| !places.iter().any(|p| p["zip"] == l["zip"])) {
        places.push(here);
    }
    for loc in places {
        let Some(zip) = loc["zip"].as_str() else { continue };
        let Some(state) = st.cache.lock().unwrap().get(zip).cloned() else { continue };
        let now = now_ms();
        if st.rain_told.lock().unwrap().get(zip).is_some_and(|at| (0..weather::RAIN_NOTICE_REST_MS).contains(&(now - at))) {
            continue;
        }
        let state = weather::advance(&state, now).unwrap_or(state);
        if let Some((title, body)) = weather::rain_notice(&state, &place_label(&loc), now) {
            st.rain_told.lock().unwrap().insert(zip.to_string(), now);
            notify(app, &format!("{RAIN_ID}{zip}-{now}"), zip, &title, &body);
        }
    }
}

/// Announce the alerts for `loc` in `state` that are news, once each (see `weather::alerts_to_announce`).
fn notify_alerts(app: &AppHandle, loc: &Value, state: &Value) {
    let st = shared(app);
    let _one = st.announcing.lock().unwrap();
    let alerts = state["alerts"].as_array().cloned().unwrap_or_default();
    let seen: Vec<Value> = setting(app, "notifiedAlerts").as_array().cloned().unwrap_or_default();
    // Three notifications at a time at most; more news waits for the next check.
    let on = flag(app, "alertNotifications");
    let warnings_only = setting(app, "alertLevel") == "warnings";
    let (news, record) = weather::alerts_to_tell(&alerts, &seen, if on { 3 } else { usize::MAX }, warnings_only, on && quiet(app));
    if record != seen {
        store(app, |d| d["notifiedAlerts"] = json!(record));
    }
    if !on {
        return;
    }
    let place = place_label(loc);
    let offset = state["utcOffset"].as_i64().unwrap_or(0) as i32;
    for alert in &news {
        let zone = state["location"]["timeZone"].as_str().unwrap_or("");
        let (title, body) = weather::alert_notice_in(alert, &place, now_ms(), offset, zone);
        notify(app, alert["id"].as_str().unwrap_or(""), loc["zip"].as_str().unwrap_or(""), &title, &body);
    }
}

// ---------------------------------------------------------------- tray

fn tray_tooltip(app: &AppHandle) -> String {
    // On a Mac it belongs to what the menu bar shows, which can be another place's turn.
    let s = if MAC { shared(app).bar.lock().unwrap().1["state"].clone() } else { shared(app).weather.lock().unwrap().clone() };
    let Some(temp) = s["current"]["temp"].as_i64() else {
        return match s["error"].as_str() {
            Some(e) if s["status"] == "error" => format!("{APP_NAME}: {e}").chars().take(120).collect(),
            _ => APP_NAME.to_string(),
        };
    };
    let deg = |v: &Value| v.as_i64().map(|n| n.to_string()).unwrap_or_else(|| "--".into());
    // Lead with what this is, so the number is never taken for a hardware temperature.
    let place = Some(place_label(&s["location"])).filter(|p| !p.is_empty());
    let offline = if s["stale"] == true { " (offline)" } else { "" };
    // Most important first: Windows shows 127 characters.
    let mut parts = vec![
        place.map_or_else(|| "Weather".to_string(), |p| format!("Weather in {p}")),
        format!("{temp}°F {}", s["current"]["condition"].as_str().unwrap_or("")).trim_end().to_string() + offline,
    ];
    if let Some(alerts) = s["alerts"].as_array().filter(|a| !a.is_empty()) {
        let more = if alerts.len() > 1 { format!(" +{}", alerts.len() - 1) } else { String::new() };
        // A statement says what it is about ("Special Weather Statement: Patchy dense fog").
        let topic = alerts[0]["topic"].as_str().filter(|t| !t.is_empty()).map(|t| format!(": {t}")).unwrap_or_default();
        // And how much it expects to fall ("Winter Storm Warning · Snow 4–8 in").
        let amount = alerts[0]["amount"].as_str().filter(|t| !t.is_empty()).map(|t| format!(" · {t}")).unwrap_or_default();
        parts.push(format!("⚠ {}{topic}{amount}{more}", alerts[0]["event"].as_str().unwrap_or("Alert")));
    } else if s["sources"]["alerts"] == false {
        parts.push("Weather alerts could not be checked".into());
    }
    if s["today"].is_object() {
        parts.push(format!("H {}° · L {}°", deg(&s["today"]["high"]), deg(&s["today"]["low"])));
    }
    if let Some(h) = s["nextPrecip"]["headline"].as_str().filter(|h| !h.is_empty()) {
        parts.push(h.to_string());
    }
    // A line that does not fit is left out whole instead of being cut in the middle.
    let mut text = String::new();
    for part in parts {
        if text.encode_utf16().count() + part.encode_utf16().count() < 127 {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&part);
        }
    }
    text
}

/// "Springfield, IL", or whichever of the two parts is known.
fn place_label(l: &Value) -> String {
    let part = |key: &str| l[key].as_str().map(str::trim).filter(|s| !s.is_empty());
    [part("city"), part("state")].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// Which right-click menu: the tray's, the desktop widget's, or the docked strip's.
#[derive(Clone, Copy, PartialEq)]
enum MenuFor {
    Tray,
    Widget,
    Strip,
}

fn build_menu(app: &AppHandle, kind: MenuFor) -> tauri::Result<Menu<Wry>> {
    let for_widget = kind == MenuFor::Widget;
    let data = settings_snapshot(app);
    let places = data["locations"].as_array().cloned().unwrap_or_default();
    let active = settings::active_zip(&data);
    let mut menu = MenuBuilder::new(app);
    // While places take turns, the selected one as a title could contradict the menu bar beside it.
    if kind == MenuFor::Tray && !(MAC && bar::rotation(&data).len() > 1) {
        let title = settings::active_location(&data).map(|l| place_label(&l)).filter(|t| !t.is_empty()).unwrap_or_else(|| APP_NAME.into());
        menu = menu.item(&MenuItemBuilder::with_id("title", title).enabled(false).build(app)?).separator();
    }
    menu = menu
        .item(&MenuItemBuilder::with_id("open", "Open WeathaDock").build(app)?)
        .item(&MenuItemBuilder::with_id("refresh", "Refresh now").build(app)?);
    if places.len() > 1 {
        let mut sub = SubmenuBuilder::new(app, "Location");
        for l in &places {
            let zip = l["zip"].as_str().unwrap_or("");
            let item = CheckMenuItemBuilder::with_id(format!("loc:{zip}"), format!("{}  {zip}", place_label(l)))
                .checked(active.as_deref() == Some(zip))
                .build(app)?;
            sub = sub.item(&item);
        }
        menu = menu.item(&sub.build()?);
    }
    let alerts = shared(app).weather.lock().unwrap()["alerts"].as_array().map_or(0, Vec::len);
    if alerts > 0 && !for_widget {
        menu = menu.item(&MenuItemBuilder::with_id("alerts", format!("Alerts ({alerts})")).build(app)?);
    }
    let check = |id: &str, label: &str, key: &str| CheckMenuItemBuilder::with_id(id, label).checked(data[key].as_bool().unwrap_or(false)).build(app);
    menu = menu.separator();
    if for_widget {
        menu = menu
            .item(&MenuItemBuilder::with_id("customize", "Customize widget…").build(app)?)
            .item(&check("lock", "Lock position", "lockPosition")?)
            .item(&check("ontop", "Keep above other windows", "widgetOnTop")?)
            .item(&MenuItemBuilder::with_id("hide", "Hide widget").build(app)?);
    } else if MAC {
        menu = with_app_items(app, menu)?;
    } else {
        menu = if docked(app) {
            menu.item(&MenuItemBuilder::with_id("undock", "Move weather to the desktop").build(app)?)
        } else {
            menu.item(&check("show", "Show desktop widget", "showWidget")?)
        };
        /* the strip's own menu leaves out the position reset: where the strip sits is not
           one right-click away. The tray keeps it. */
        if kind == MenuFor::Tray {
            menu = menu.item(&MenuItemBuilder::with_id("reset", "Reset widget and taskbar positions").build(app)?);
        }
        menu = with_app_items(app, menu)?;
    }
    menu.separator().item(&MenuItemBuilder::with_id("quit", "Quit WeathaDock").build(app)?).build()
}

/// Settings, and the update when there is one.
fn with_app_items<'a>(app: &AppHandle, menu: MenuBuilder<'a, Wry, AppHandle>) -> tauri::Result<MenuBuilder<'a, Wry, AppHandle>> {
    let menu = menu.item(&MenuItemBuilder::with_id("settings", if MAC { "Settings…" } else { "Settings" }).build(app)?);
    Ok(match app.state::<Updater>().available() {
        Some(version) => menu.item(&MenuItemBuilder::with_id("update", format!("Update to {version} now")).build(app)?),
        None => menu,
    })
}

fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "open" => open_detail(app, "overview"),
        "alerts" => open_detail(app, "alerts"),
        "settings" => open_detail(app, "settings"),
        "customize" => open_detail(app, "widget"),
        "refresh" => {
            spawn_refresh(app, true);
            spawn_refresh_others(app, true);
        }
        "show" => apply_settings(app, &json!({ "showWidget": !flag(app, "showWidget") })),
        "hide" => apply_settings(app, &json!({ "showWidget": false })),
        "undock" => apply_settings(app, &json!({ "placement": "desktop", "showWidget": true })),
        "lock" => apply_settings(app, &json!({ "lockPosition": !flag(app, "lockPosition") })),
        "ontop" => apply_settings(app, &json!({ "widgetOnTop": !flag(app, "widgetOnTop") })),
        "reset" => {
            store(app, |d| {
                d["widgetPos"] = Value::Null;
                d["pillPos"] = Value::Null;
            });
            rebuild_widget(app);
            place_pill(app);
        }
        "update" => {
            // The window shows how far the download is, and why if it fails.
            open_detail(app, "settings");
            start_update(app);
        }
        "quit" => quit(app),
        "close" | "close-q" => {
            if let Some(w) = app.webview_windows().values().find(|w| w.is_focused().unwrap_or(false)) {
                let _ = w.close();
            }
        }
        other => {
            if let Some(zip) = other.strip_prefix("loc:") {
                set_active(app, zip);
            }
        }
    }
}

fn update_tray(app: &AppHandle) {
    let Some(tray) = app.tray_by_id("main") else { return };
    let _ = tray.set_tooltip(Some(tray_tooltip(app)));
    if let Ok(menu) = build_menu(app, MenuFor::Tray) {
        let _ = tray.set_menu(Some(menu));
    }
}

/// Either/or: in "tray" mode the tray icon is the temperature; in "taskbar" mode the pill
/// carries the weather and the tray shows the plain app glyph.
fn apply_tray_image(app: &AppHandle) {
    if MAC {
        return; // the menu bar item is drawn by `present_bar`
    }
    let Some(tray) = app.tray_by_id("main") else { return };
    let number = shared(app).tray_number.lock().unwrap().clone();
    let bytes = match (setting(app, "coveredMode").as_str(), number) {
        (Some("tray"), Some(png)) if !docked(app) => png,
        _ => TRAY_PLAIN.to_vec(),
    };
    if let Ok(image) = tauri::image::Image::from_bytes(&bytes) {
        let _ = tray.set_icon(Some(image));
    }
}

fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip(APP_NAME)
        .menu(&build_menu(app, MenuFor::Tray)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, rect, .. } = event {
                let (at, size) = (rect.position.to_physical::<i32>(1.0), rect.size.to_physical::<i32>(1.0));
                toggle_quick(tray.app_handle(), (at.x, at.y, size.width, size.height));
            }
        });
    if !MAC {
        if let Ok(image) = tauri::image::Image::from_bytes(TRAY_PLAIN) {
            builder = builder.icon(image);
        }
    }
    let _tray = builder.build(app)?;
    #[cfg(target_os = "macos")]
    macos::place_item(&_tray);
    #[cfg(target_os = "macos")]
    macos::watch_room(app);
    Ok(())
}

// ---------------------------------------------------------------- windows

/// Windows must not be created on the main thread while the event loop is busy with the call
/// that asked for them (menu clicks, tray clicks, commands), so creation happens on a worker.
fn off_main(app: &AppHandle, work: impl FnOnce(&AppHandle) + Send + 'static) {
    let app = app.clone();
    std::thread::spawn(move || work(&app));
}

fn page(app: &AppHandle, file: &str) -> WebviewUrl {
    WebviewUrl::App(format!("{file}?glass={}&platform={}", glass(app), if MAC { "darwin" } else { "win32" }).into())
}

fn window(app: &AppHandle, label: &str) -> Option<WebviewWindow> {
    app.get_webview_window(label)
}

/// Hide a window that `show_inactive` showed. Those windows are shown with Win32 directly, so
/// the window library still believes they are hidden and its own `hide()` would do nothing.
fn hide_window(w: &WebviewWindow) {
    #[cfg(windows)]
    if let Some(h) = win32::handle_of(w) {
        win32::hide(h);
        return;
    }
    let _ = w.hide();
}

fn show_inactive(w: &WebviewWindow) {
    #[cfg(windows)]
    if let Some(h) = win32::handle_of(w) {
        win32::show_no_activate(h);
        return;
    }
    let _ = w.show();
}

/// Work area (x, y, width, height in physical px) and scale of the monitor a window is on.
fn work_area(app: &AppHandle, near: Option<(i32, i32)>) -> (i32, i32, i32, i32, f64) {
    let monitor = near
        .and_then(|(x, y)| app.monitor_from_point(x as f64, y as f64).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    match monitor {
        Some(m) => {
            let a = m.work_area();
            (a.position.x, a.position.y, a.size.width as i32, a.size.height as i32, m.scale_factor())
        }
        None => (0, 0, 1920, 1080, 1.0),
    }
}

fn saved_point(v: &Value) -> Option<(i32, i32)> {
    Some((v["x"].as_i64()? as i32, v["y"].as_i64()? as i32))
}

fn create_widget(app: &AppHandle) {
    off_main(app, create_widget_now);
}

fn create_widget_now(app: &AppHandle) {
    // Docked on the taskbar, the strip carries the weather: no desktop widget, and none of the
    // memory its page would take.
    if MAC || docked(app) || window(app, "widget").is_some() {
        return;
    }
    let frosted = glass(app) == "frosted";
    let mut builder = WebviewWindowBuilder::new(app, "widget", page(app, "widget.html"))
        .title(APP_NAME)
        .inner_size(380.0, 420.0)
        .decorations(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        .shadow(false)
        .focused(false)
        .focusable(false)
        .visible(false)
        .always_on_top(flag(app, "widgetOnTop"))
        .initialization_script(BRIDGE)
        .additional_browser_args(BROWSER_ARGS);
    #[cfg(not(target_os = "macos"))]
    {
        builder = builder.transparent(true);
    }
    if frosted {
        builder = builder.effects(tauri::window::EffectsBuilder::new().effect(tauri::window::Effect::Acrylic).build());
    }
    let Ok(w) = builder.build() else { return };
    // Park it where it was left, or in the top-right corner of the main screen.
    let saved = saved_point(&setting(app, "widgetPos")).filter(|&(x, y)| {
        let (ax, ay, aw, ah, _) = work_area(app, Some((x, y)));
        x + 60 > ax && x < ax + aw - 40 && y + 20 > ay && y < ay + ah - 20
    });
    let (ax, ay, aw, _, scale) = work_area(app, None);
    let (x, y) = saved.unwrap_or((ax + aw - ((380.0 + 28.0) * scale) as i32, ay + (28.0 * scale) as i32));
    let _ = w.set_position(PhysicalPosition::new(x, y));
    #[cfg(windows)]
    if let Some(h) = win32::handle_of(&w) {
        win32::make_widget_window(h);
    }
    if widget_enabled(app) {
        show_widget(app);
    }
}

fn show_widget(app: &AppHandle) {
    let Some(w) = window(app, "widget") else { return };
    let on_top = flag(app, "widgetOnTop");
    show_inactive(&w);
    // Above or below other windows is set with Win32 directly, never through the window
    // library: it believes this window is hidden (it is shown with Win32 too) and would hide
    // it again, and rewrite its styles, whenever the setting changed.
    #[cfg(windows)]
    if let Some(h) = win32::handle_of(&w) {
        win32::set_topmost(h, on_top);
        if !on_top {
            win32::send_to_bottom(h);
        }
    }
    #[cfg(not(windows))]
    let _ = w.set_always_on_top(on_top);
}

fn rebuild_widget(app: &AppHandle) {
    // The glass style is fixed when a window is created, so make a new one.
    if let Some(w) = window(app, "widget") {
        let _ = w.destroy();
    }
    off_main(app, |app| {
        std::thread::sleep(Duration::from_millis(150));
        create_widget_now(app);
    });
}

/// Where the docked strip belongs at this moment (see `dock::home`). A taskbar that has slid out of
/// sight is not asked again: the strip stays where the taskbar is when it shows.
#[cfg(windows)]
fn dock_home_now(app: &AppHandle, bar: &win32::Rect, scale: f64) -> Option<dock::Home> {
    let before = *shared(app).dock_home.lock().unwrap();
    let tucked = win32::taskbar_tucked_by(bar);
    if before.is_some() && tucked > 0 {
        return before;
    }
    let bar = (bar.left, bar.top - tucked, bar.right, bar.bottom - tucked);
    dock::home(win32::taskbar_free_left(), before, bar, win32::taskbar_is_centered(), scale)
}

/// How long the taskbar must be still before the docked strip looks at it: its buttons slide to
/// their places when an app opens or closes.
#[cfg(windows)]
const STILL: Duration = Duration::from_millis(350);

/// Keep the docked strip clear of the taskbar's buttons and its text readable on a light or a dark
/// taskbar. Windows tells when something about the taskbar changes (`win32::watch_taskbar`); until
/// then this thread sleeps. It is a thread of its own because the taskbar can be slow to answer.
#[cfg(windows)]
fn follow_taskbar(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let changes = win32::watch_taskbar();
        let mut moves = None;
        while let Ok(mut why) = changes.recv() {
            if why == "new taskbar" {
                moves = None;
            }
            let look = || {
                let pill = window(&app, "pill").filter(|w| docked(&app) && w.is_visible().unwrap_or(false))?;
                let (bar, _) = win32::taskbar_rects()?;
                Some((dock_home_now(&app, &bar, pill.scale_factor().unwrap_or(1.0)), win32::taskbar_is_light()))
            };
            // Two looks with the same answer, and nothing new in between: the buttons are at rest.
            let mut before = None;
            let seen = loop {
                while let Ok(next) = changes.recv_timeout(STILL) {
                    if next == "new taskbar" {
                        moves = None;
                    }
                    why = next;
                }
                let seen = look();
                if seen.is_none() || seen == before {
                    break seen;
                }
                before = seen;
            };
            if moves.is_none() && docked(&app) {
                moves = win32::on_start_moved();
                trace(format!("told when Start moves: {}", moves.is_some()));
            }
            let Some(seen) = seen else { continue };
            let now = (*shared(&app).dock_home.lock().unwrap(), shared(&app).dock.lock().unwrap().1);
            trace(format!("taskbar ({why}): {now:?} -> {seen:?}"));
            if seen != now {
                place_pill(&app);
            }
        }
    });
}

/// Where the pill goes, in physical px: the edge that stays put when its width changes, its top and
/// its height.
#[derive(Clone, Copy)]
struct Spot {
    edge: Edge,
    y: i32,
    height: i32,
}
#[derive(Clone, Copy)]
#[cfg_attr(not(windows), allow(dead_code))]
enum Edge {
    Left(i32),
    Right(i32),
}

/// What a look at the taskbar tells: where the pill goes, its home when docked, and whether the
/// taskbar is light (nothing when there is no usable taskbar).
struct Look {
    spot: Spot,
    home: Option<dock::Home>,
    light: Option<bool>,
}

/// Where the pill belongs: docked left of the Start button, or over the taskbar just left of the
/// tray icons.
fn pill_spot(app: &AppHandle) -> Look {
    #[cfg(windows)]
    if let Some((bar, tray)) = win32::taskbar_rects() {
        let height = bar.bottom - bar.top;
        let horizontal = bar.right - bar.left > height * 3;
        if horizontal && height >= 30 {
            let scale = window(app, "pill").and_then(|w| w.scale_factor().ok()).unwrap_or(1.0);
            // Docked: the empty stretch left of the Start button on a centered taskbar.
            let home = if docked(app) { dock_home_now(app, &bar, scale) } else { None };
            let light = Some(win32::taskbar_is_light());
            if let Some(h) = home {
                return Look { spot: Spot { edge: Edge::Left(h.x), y: h.bar.1, height }, home, light };
            }
            // Otherwise (no free stretch, for example left-aligned icons) it sits by the tray.
            let right = tray.map(|t| t.left).filter(|&l| l > (bar.left + bar.right) / 2).unwrap_or(bar.right - 340) - 8;
            return Look { spot: Spot { edge: Edge::Right(right), y: bar.top, height }, home, light };
        }
    }
    // No usable taskbar: float in the bottom-right corner of the work area instead.
    let (ax, ay, aw, ah, scale) = work_area(app, None);
    let height = (44.0 * scale) as i32;
    Look { spot: Spot { edge: Edge::Right(ax + aw - (16.0 * scale) as i32), y: ay + ah - height - (12.0 * scale) as i32, height }, home: None, light: None }
}

/// Look where the pill belongs now and keep the answer. The taskbar can take a while to answer and
/// several threads ask: the look that began last counts, not the one that ended last.
fn look_for_pill(app: &AppHandle) {
    static LOOKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let number = LOOKS.fetch_add(1, Ordering::Relaxed);
    let look = pill_spot(app);
    let st = shared(app);
    let mut last = st.spot.lock().unwrap();
    if last.as_ref().is_some_and(|l| l.0 > number) {
        return;
    }
    *last = Some((number, look.spot));
    let Some(light) = look.light else { return };
    *st.dock_home.lock().unwrap() = look.home;
    let dock = (look.home.map_or(0, |h| h.room), light);
    let changed = std::mem::replace(&mut *st.dock.lock().unwrap(), dock) != dock;
    drop(last);
    if changed {
        trace(format!("pill: docked={} dock={dock:?}", docked(app)));
        let _ = app.emit("sky:dock", dock_info(app));
    }
}

/// Put the pill where it belongs.
fn place_pill(app: &AppHandle) {
    look_for_pill(app);
    fit_pill(app);
}

/// Give the pill the width its page asked for last, at the place found last. Only the main thread
/// does this, with what holds at that moment. When every thread set the size it knew of, an old
/// width could arrive after the new one, and the words stayed cut off.
fn fit_pill(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let app = &handle;
        let (st, Some(w)) = (shared(app), window(app, "pill")) else { return };
        let Some((_, spot)) = *st.spot.lock().unwrap() else { return };
        let width = {
            let mut sizes = st.sizes.lock().unwrap();
            let size = sizes.entry("pill".into()).or_insert((180, 0));
            size.1 = spot.height as u32;
            size.0
        };
        let x = match spot.edge {
            Edge::Left(x) => x,
            Edge::Right(x) => x - width as i32,
        };
        // The dock has one fixed home; only the floating pill remembers where it was dragged.
        let kept = if st.dock.lock().unwrap().0 > 0 { None } else { saved_point(&setting(app, "pillPos")) };
        let (x, y) = kept.unwrap_or((x, spot.y));
        let _ = w.set_size(PhysicalSize::new(width, spot.height as u32));
        let _ = w.set_position(PhysicalPosition::new(x, y));
    });
}

/// The taskbar pill has its own webview, so it only exists in "taskbar" mode.
fn sync_pill(app: &AppHandle) {
    off_main(app, sync_pill_now);
}

fn sync_pill_now(app: &AppHandle) {
    let wanted = !MAC && (docked(app) || setting(app, "coveredMode") == "taskbar");
    match (wanted, window(app, "pill")) {
        (true, None) => {
            let builder = WebviewWindowBuilder::new(app, "pill", page(app, "pill.html"))
                .title("WeathaDock taskbar")
                .inner_size(180.0, 48.0)
                .decorations(false)
                .resizable(false)
                .maximizable(false)
                .minimizable(false)
                .skip_taskbar(true)
                .shadow(false)
                .focused(false)
                .focusable(false)
                .visible(false)
                .always_on_top(true)
                .initialization_script(BRIDGE)
                .additional_browser_args(BROWSER_ARGS);
            #[cfg(not(target_os = "macos"))]
            let builder = builder.transparent(true);
            if let Ok(_w) = builder.build() {
                #[cfg(windows)]
                if let Some(h) = win32::handle_of(&_w) {
                    win32::make_widget_window(h);
                }
                place_pill(app);
            }
        }
        (false, Some(w)) => {
            let _ = w.destroy();
        }
        _ => {}
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn set_pill_visible(app: &AppHandle, visible: bool) {
    let Some(w) = window(app, "pill") else { return };
    if w.is_visible().unwrap_or(false) == visible {
        return;
    }
    if visible {
        place_pill(app);
        show_inactive(&w);
    } else {
        hide_window(&w);
    }
}

/// Open the main window on the place the menu bar or the taskbar strip is showing.
fn open_shown(app: &AppHandle, section: &str) {
    open_place(app, shown_place(app), section);
}

fn shown_place(app: &AppHandle) -> Option<String> {
    if rotating(app).is_empty() { None } else { shared(app).bar.lock().unwrap().0.clone() }
}

// The quick-look panel: what a click on the strip, the tray icon or the menu bar item opens. The
// full window is one more click away.

/// What the panel stands beside (x, y, width, height in physical px), and where it is in its life.
#[derive(Default)]
struct Quick {
    beside: (i32, i32, i32, i32),
    open: bool,
    /// Counts the openings, so that a page left unused for a while can be told from one in use.
    uses: u64,
    closed: Option<std::time::Instant>,
}

/// How long the closed panel's page is kept for the next click before its memory is given back.
const QUICK_KEPT: Duration = Duration::from_secs(120);

fn toggle_quick(app: &AppHandle, beside: (i32, i32, i32, i32)) {
    if active_location(app).is_none() {
        return open_setup(app);
    }
    let st = shared(app);
    {
        let mut q = st.quick.lock().unwrap();
        // A click beside the panel has already closed it when that took the focus from it.
        if !q.open && q.closed.is_some_and(|at| at.elapsed() < Duration::from_millis(400)) {
            q.closed = None;
            return;
        }
        if !q.open {
            q.beside = beside;
            q.uses += 1;
        }
        q.open = !q.open;
        if q.open {
            drop(q);
            return off_main(app, open_quick_now);
        }
    }
    hide_quick(app, true);
}

fn open_quick_now(app: &AppHandle) {
    if let Some(zip) = shown_place(app).filter(|zip| active_zip(app).as_ref() != Some(zip)) {
        set_active(app, &zip);
    }
    if updated_ms(&shared(app).weather.lock().unwrap()).map_or(true, |at| now_ms() - at > 60_000) {
        spawn_refresh(app, false);
    }
    if window(app, "quick").is_some() {
        return show_quick(app);
    }
    let builder = WebviewWindowBuilder::new(app, "quick", page(app, "quick.html"))
        .title("WeathaDock quick look")
        .inner_size(360.0, 560.0)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .visible(false)
        .background_color(tauri::window::Color(20, 26, 38, 255))
        .initialization_script(BRIDGE)
        .additional_browser_args(BROWSER_ARGS);
    let Ok(w) = framed(builder).build() else { return };
    #[cfg(target_os = "macos")]
    macos::hide_window_buttons(&w);
    let handle = app.clone();
    w.on_window_event(move |event| match event {
        tauri::WindowEvent::Focused(false) => {
            // Focus moves about while the panel and its page come up: see where it ends.
            let app = handle.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(120)).await;
                if window(&app, "quick").is_some_and(|w| !has_focus(&w)) {
                    close_quick(&app);
                }
            });
        }
        tauri::WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            close_quick(&handle);
        }
        _ => {}
    });
    // The page shows the panel when it knows its height; should it not get that far, show it anyway.
    std::thread::sleep(Duration::from_millis(1500));
    if !w.is_visible().unwrap_or(true) {
        show_quick(app);
    }
}

fn has_focus(w: &WebviewWindow) -> bool {
    #[cfg(windows)]
    if let Some(h) = win32::handle_of(w) {
        return win32::is_foreground(h);
    }
    w.is_focused().unwrap_or(false)
}

/// Put the panel beside what was clicked, inside the screen, and bring it up.
fn show_quick(app: &AppHandle) {
    let Some(w) = window(app, "quick") else { return };
    let st = shared(app);
    let (x, y, width, height) = {
        let q = st.quick.lock().unwrap();
        if !q.open {
            return;
        }
        q.beside
    };
    let asked = st.sizes.lock().unwrap().get("quick").copied(); // the window may take a moment to get there
    let Some(size) = asked.or_else(|| w.inner_size().ok().map(|s| (s.width, s.height))) else { return };
    let (ax, ay, aw, ah, scale) = work_area(app, Some((x + width / 2, y + height / 2)));
    let (at_x, at_y) = bar::beside((x, y, width, height), (size.0 as i32, size.1 as i32), (ax, ay, aw, ah), (8.0 * scale) as i32);
    let _ = w.set_position(PhysicalPosition::new(at_x, at_y));
    if !w.is_visible().unwrap_or(false) {
        let _ = w.show();
        let _ = w.set_focus();
        trace("quick look: open".into());
    }
    trace(format!("quick look: {}x{} at {at_x},{at_y} beside {x},{y} {width}x{height}", size.0, size.1));
}

fn close_quick(app: &AppHandle) {
    let st = shared(app);
    {
        let mut q = st.quick.lock().unwrap();
        if !q.open {
            return;
        }
        q.open = false;
        q.closed = Some(std::time::Instant::now());
    }
    hide_quick(app, true);
}

/// `back`: the app that was in front before gets the keyboard and the menu bar back.
fn hide_quick(app: &AppHandle, back: bool) {
    let Some(w) = window(app, "quick") else { return };
    let _ = w.hide();
    trace("quick look: closed".into());
    #[cfg(not(target_os = "macos"))]
    let _ = back; // Windows sees to that itself
    #[cfg(target_os = "macos")]
    if back && !["detail", "setup"].iter().any(|l| window(app, l).is_some_and(|w| w.is_visible().unwrap_or(false))) {
        let _ = app.hide();
    }
    let uses = shared(app).quick.lock().unwrap().uses;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(QUICK_KEPT).await;
        let unused = shared(&app).quick.lock().is_ok_and(|q| !q.open && q.uses == uses);
        if let (true, Some(w)) = (unused, window(&app, "quick")) {
            let _ = w.destroy();
        }
    });
}

/// Open the main window on a saved place, or on the selected one.
fn open_place(app: &AppHandle, zip: Option<String>, section: &str) {
    if let Some(zip) = zip.filter(|zip| active_zip(app).as_ref() != Some(zip)) {
        set_active(app, &zip);
    }
    open_detail(app, section);
}

/// The frame of the two app windows: none on Windows, where the page draws its own title bar;
/// on a Mac the system's buttons sit over the page.
fn framed<'a>(builder: WebviewWindowBuilder<'a, Wry, AppHandle>) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(14.0, 20.0))
        // The pages are dark: the system's buttons have to show up on them in the background too.
        .theme(Some(tauri::Theme::Dark));
    #[cfg(not(target_os = "macos"))]
    let builder = builder.decorations(false);
    builder
}

fn open_detail(app: &AppHandle, section: &str) {
    let section = section.to_string();
    off_main(app, move |app| open_detail_now(app, &section));
}

fn open_detail_now(app: &AppHandle, section: &str) {
    if active_location(app).is_none() {
        return open_setup_now(app);
    }
    let section = if SECTIONS.contains(&section) { section } else { "overview" };
    // Opening the app is a good moment to make sure the numbers are current.
    let stale = updated_ms(&shared(app).weather.lock().unwrap()).map_or(true, |at| now_ms() - at > 60_000);
    if stale {
        spawn_refresh(app, false);
    }
    if let Some(w) = window(app, "detail") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = w.emit("sky:navigate", section);
        return;
    }
    *shared(app).pending_section.lock().unwrap() = Some(section.to_string());
    // Never larger than the screen it opens on (small or heavily scaled displays).
    let (_, _, area_w, area_h, scale) = work_area(app, None);
    let fit = |want: f64, have: i32| want.min(have as f64 / scale - 32.0).max(420.0);
    let (width, height) = (fit(1000.0, area_w), fit(700.0, area_h));
    let mut builder = framed(WebviewWindowBuilder::new(app, "detail", page(app, "detail.html")))
        .title(APP_NAME)
        .inner_size(width, height)
        .min_inner_size(width.min(780.0), height.min(560.0))
        .background_color(tauri::window::Color(18, 23, 34, 255))
        .initialization_script(BRIDGE)
        .additional_browser_args(BROWSER_ARGS);
    let saved = setting(app, "detailBounds");
    let size = saved["width"].as_u64().zip(saved["height"].as_u64()).filter(|&(w, h)| w >= 600 && h >= 400);
    if size.is_none() {
        builder = builder.center();
    }
    let Ok(w) = builder.build() else { return };
    if let Some((width, height)) = size {
        let (_, _, area_w, area_h, _) = work_area(app, saved_point(&saved));
        let _ = w.set_size(PhysicalSize::new((width as u32).min(area_w as u32), (height as u32).min(area_h as u32)));
        match saved_point(&saved).filter(|&(x, y)| {
            let (ax, ay, aw, ah, _) = work_area(app, Some((x, y)));
            x + 200 > ax && x < ax + aw - 100 && y >= ay - 10 && y < ay + ah - 100
        }) {
            Some((x, y)) => {
                let _ = w.set_position(PhysicalPosition::new(x, y));
            }
            None => {
                let _ = w.center();
            }
        }
    }
    if MAC {
        // An app without a Dock icon does not come to the front with its new window by itself.
        let _ = w.set_focus();
    }
    let handle = app.clone();
    w.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { .. } = event {
            let Some(w) = window(&handle, "detail") else { return };
            if w.is_maximized().unwrap_or(false) || w.is_minimized().unwrap_or(false) {
                return;
            }
            if let (Ok(p), Ok(s)) = (w.outer_position(), w.inner_size()) {
                store(&handle, |d| d["detailBounds"] = json!({ "x": p.x, "y": p.y, "width": s.width, "height": s.height }));
            }
        }
    });
}

fn open_setup(app: &AppHandle) {
    off_main(app, open_setup_now);
}

fn open_setup_now(app: &AppHandle) {
    if let Some(w) = window(app, "setup") {
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let built = framed(WebviewWindowBuilder::new(app, "setup", page(app, "setup.html")))
        .title("Welcome to WeathaDock")
        .inner_size(520.0, if MAC { 440.0 } else { 640.0 })
        .resizable(false)
        .maximizable(false)
        .minimizable(!MAC)
        .background_color(tauri::window::Color(18, 23, 34, 255))
        .center()
        .initialization_script(BRIDGE)
        .additional_browser_args(BROWSER_ARGS)
        .build();
    if let (true, Ok(w)) = (MAC, built) {
        // The system's close button does what the page's own does on Windows.
        let _ = w.set_focus();
        let app = app.clone();
        w.on_window_event(move |event| {
            if matches!(event, tauri::WindowEvent::CloseRequested { .. }) && active_location(&app).is_none() {
                quit(&app);
            }
        });
    }
}

fn start_app(app: &AppHandle) {
    create_widget(app);
    sync_pill(app);
    spawn_refresh(app, false);
    spawn_refresh_others(app, false);
    #[cfg(target_os = "macos")]
    if flag(app, "alertNotifications") {
        macos::ask_to_notify();
    }
}

fn quit(app: &AppHandle) {
    shared(app).quitting.store(true, Ordering::Relaxed);
    app.exit(0);
}

// ---------------------------------------------------------------- desktop / taskbar switching

#[cfg(windows)]
fn tick(app: &AppHandle) {
    let widget = window(app, "widget").and_then(|w| Some((win32::handle_of(&w)?, w)));
    let pill = window(app, "pill").and_then(|w| win32::handle_of(&w));
    // Docked, there is no widget: the strip is then the window the checks are about.
    let Some(target) = widget.as_ref().map(|w| w.0).or(pill) else { return };
    let snap = win32::snapshot(target);
    let mut covered = true;
    if let Some((handle, widget)) = widget {
        let widget_on = widget_enabled(app);
        let visible = widget.is_visible().unwrap_or(false);
        let on_top = flag(app, "widgetOnTop");
        let st = shared(app);
        let mut c = st.covered.lock().unwrap();

        // Keep the widget at desktop level: bring it forward when the desktop itself is in front
        // (for example after Win+D), and tuck it under other apps as soon as one is used.
        if widget_on && visible && !on_top {
            if snap.desktop_foreground && !c.desktop_was_foreground {
                win32::raise(handle);
            }
            if !snap.desktop_foreground && c.desktop_was_foreground && !snap.foreground_is_ours {
                win32::send_to_bottom(handle);
            }
        }
        c.desktop_was_foreground = snap.desktop_foreground;

        let now_covered = !widget_on || !visible || (!on_top && !snap.desktop_foreground && snap.coverage >= COVERED_AT);
        // Two matching readings in a row before switching, so a window dragged past does not flicker.
        c.votes = if now_covered == c.covered { 0 } else { c.votes + 1 };
        if c.votes >= 2 {
            c.covered = now_covered;
            c.votes = 0;
        }
        covered = c.covered;
        // A widget kept above other windows steps back while a game, video or presentation has the
        // whole screen, and returns afterwards.
        // Only the monitor each window is on matters: a game on another screen changes nothing.
        let widget_fullscreen = win32::fullscreen_on(snap.fullscreen, handle);
        if widget_fullscreen != c.fullscreen {
            c.fullscreen = widget_fullscreen;
            trace(format!("fullscreen on the widget's monitor -> {widget_fullscreen}"));
            if widget_on && on_top {
                // With Win32 directly, for the reason given in `show_widget`.
                win32::set_topmost(handle, !widget_fullscreen);
                if widget_fullscreen {
                    win32::send_to_bottom(handle);
                }
            }
        }
    }

    let Some(pill) = pill else { return };
    let show = covered && !win32::fullscreen_on(snap.fullscreen, pill);
    set_pill_visible(app, show);
    if show {
        win32::keep_on_top(pill); // the taskbar likes to climb back over it
    }
}

fn start_ticking(app: &AppHandle) {
    #[cfg(windows)]
    {
        let app = app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(TICK);
            tick(&app);
        });
    }
    #[cfg(not(windows))]
    let _ = (app, TICK, COVERED_AT);
}

// ---------------------------------------------------------------- settings changes

fn apply_login_item(app: &AppHandle) {
    // Only the installed app registers itself, never a development build.
    if cfg!(debug_assertions) {
        return;
    }
    #[cfg(target_os = "macos")]
    if !macos::is_installed() {
        return;
    }
    let launcher = app.autolaunch();
    let _ = if flag(app, "launchAtLogin") { launcher.enable() } else { launcher.disable() };
}

fn apply_settings(app: &AppHandle, patch: &Value) {
    let before = settings_snapshot(app);
    let clean = settings::sanitize_patch(patch, &before);
    store(app, |d| {
        for (k, v) in &clean {
            d[k.as_str()] = v.clone();
        }
    });
    let after = settings_snapshot(app);
    let changed = |key: &str| before[key] != after[key];
    if changed("launchAtLogin") {
        apply_login_item(app);
    }
    if changed("rotate") {
        present_bar(app);
        spawn_refresh_others(app, false);
    }
    if changed("taskbar") {
        present_bar(app);
    }
    #[cfg(target_os = "macos")]
    if (changed("alertNotifications") && flag(app, "alertNotifications")) || (changed("rainNotices") && flag(app, "rainNotices")) {
        macos::ask_to_notify();
    }
    if changed("glass") {
        rebuild_widget(app);
        if let Some(pill) = window(app, "pill") {
            let _ = pill.destroy();
        }
    }
    // A hidden widget picks the setting up when it is shown again.
    if changed("widgetOnTop") && !changed("glass") && widget_enabled(app) {
        show_widget(app);
    }
    if changed("showWidget") || changed("placement") {
        match window(app, "widget") {
            // Docked, the strip carries the weather: the widget and its page are let go.
            Some(w) if docked(app) => {
                let _ = w.destroy();
            }
            Some(w) if !widget_enabled(app) => hide_window(&w),
            Some(_) => show_widget(app),
            None => create_widget(app),
        }
    }
    if changed("coveredMode") || changed("glass") || changed("placement") {
        apply_tray_image(app);
        off_main(app, |app| {
            std::thread::sleep(Duration::from_millis(200));
            sync_pill_now(app);
            place_pill(app);
        });
    }
    publish_settings(app);
}

fn set_active(app: &AppHandle, zip: &str) {
    if !settings_snapshot(app)["locations"].as_array().into_iter().flatten().any(|l| l["zip"] == zip) {
        return;
    }
    store(app, |d| d["activeZip"] = json!(zip));
    // Show what is already known for this place straight away, then fetch fresh data.
    let st = shared(app);
    *st.failure.lock().unwrap() = None;
    st.partial.store(false, Ordering::Relaxed);
    present(app);
    publish_settings(app);
    spawn_refresh(app, true);
}

// ---------------------------------------------------------------- commands

#[tauri::command]
fn get_state(app: AppHandle) -> Value {
    shared(&app).weather.lock().unwrap().clone()
}

#[tauri::command]
fn get_settings(app: AppHandle) -> Value {
    settings::public_settings(&settings_snapshot(&app))
}

#[tauri::command]
fn set_settings(app: AppHandle, patch: Value) -> Value {
    apply_settings(&app, &patch);
    settings::public_settings(&settings_snapshot(&app))
}

#[tauri::command]
fn get_locations(app: AppHandle) -> Value {
    settings::public_locations(&settings_snapshot(&app))
}

#[tauri::command]
async fn lookup_zip(app: AppHandle, zip: String) -> Value {
    app.state::<Net>().lookup_zip(&zip).await
}

fn place_of(found: &Value) -> Value {
    json!({ "zip": found["zip"], "city": found["city"], "state": found["state"], "lat": found["lat"], "lon": found["lon"] })
}

#[tauri::command]
async fn add_location(app: AppHandle, zip: String) -> Value {
    let found = app.state::<Net>().lookup_zip(&zip).await;
    if found["ok"] != true {
        return found;
    }
    let place = place_of(&found);
    // Read, change and write in one step, so two additions at once cannot lose one.
    let mut full = false;
    store(&app, |d| {
        let mut list: Vec<Value> = d["locations"].as_array().cloned().unwrap_or_default();
        list.retain(|l| l["zip"] != place["zip"]);
        full = list.len() >= 12;
        if !full {
            list.push(place.clone());
            d["locations"] = json!(list);
        }
    });
    if full {
        return json!({ "ok": false, "error": "You can keep up to 12 locations. Remove one first." });
    }
    set_active(&app, place["zip"].as_str().unwrap_or(""));
    json!({ "ok": true, "place": { "zip": place["zip"], "city": place["city"], "state": place["state"] } })
}

#[tauri::command]
fn remove_location(app: AppHandle, zip: String) {
    let was_active = active_zip(&app).as_deref() == Some(zip.as_str());
    let mut first = None;
    store(&app, |d| {
        let list: Vec<Value> = d["locations"].as_array().cloned().unwrap_or_default();
        if list.len() <= 1 || !list.iter().any(|l| l["zip"] == zip.as_str()) {
            return; // the last place stays, and so does one that is not in the list
        }
        let rest: Vec<Value> = list.into_iter().filter(|l| l["zip"] != zip.as_str()).collect();
        first = rest[0]["zip"].as_str().map(String::from);
        d["locations"] = json!(rest);
        if let Some(turns) = d["rotate"].as_array_mut() {
            turns.retain(|z| z != zip.as_str());
        }
    });
    let Some(first) = first else { return };
    shared(&app).cache.lock().unwrap().remove(&zip);
    if was_active {
        set_active(&app, &first);
    } else {
        publish_settings(&app);
        present_bar(&app);
    }
}

#[tauri::command]
fn set_active_location(app: AppHandle, zip: String) {
    set_active(&app, &zip);
}

#[tauri::command]
async fn complete_setup(app: AppHandle, zip: String, glass: String) -> Value {
    let found = app.state::<Net>().lookup_zip(&zip).await;
    if found["ok"] != true {
        return json!({ "ok": false, "error": found["error"] });
    }
    let place = place_of(&found);
    let style = if ["none", "clear", "frosted"].contains(&glass.as_str()) { glass } else { "none".into() };
    store(&app, |d| {
        d["activeZip"] = place["zip"].clone();
        d["locations"] = json!([place.clone()]);
        d["glass"] = json!(style);
    });
    *shared(&app).failure.lock().unwrap() = None;
    present(&app);
    apply_login_item(&app);
    start_app(&app);
    if let Some(w) = window(&app, "setup") {
        let _ = w.close();
    }
    publish_settings(&app);
    json!({ "ok": true })
}

#[tauri::command]
async fn refresh_now(app: AppHandle) {
    spawn_refresh_others(&app, true);
    refresh(&app, true).await;
}

#[tauri::command]
fn open_detail_cmd(app: AppHandle, window: WebviewWindow, section: Option<String>) {
    let section = section.as_deref().unwrap_or("overview");
    match window.label() {
        // An alert is read in full; everything else on the strip opens the quick look.
        "pill" if section != "alerts" => {
            let (Ok(at), Ok(size)) = (window.outer_position(), window.outer_size()) else { return };
            toggle_quick(&app, (at.x, at.y, size.width as i32, size.height as i32));
        }
        "pill" => {
            close_quick(&app);
            open_shown(&app, section);
        }
        "quick" => {
            shared(&app).quick.lock().unwrap().open = false;
            hide_quick(&app, false);
            open_detail(&app, section);
        }
        _ => open_detail(&app, section),
    }
}

#[tauri::command]
fn take_pending_section(app: AppHandle, window: WebviewWindow) -> Option<String> {
    if window.label() != "detail" {
        return None;
    }
    shared(&app).pending_section.lock().unwrap().take()
}

#[tauri::command]
fn window_control(app: AppHandle, window: WebviewWindow, action: String) {
    let label = window.label().to_string();
    if label == "quick" && action == "close" {
        return close_quick(&app);
    }
    if label != "detail" && label != "setup" {
        return;
    }
    match action.as_str() {
        // Closing setup before finishing it leaves nothing running, so quit.
        "close" if label == "setup" && active_location(&app).is_none() => quit(&app),
        "close" => {
            let _ = window.close();
        }
        "minimize" => {
            let _ = window.minimize();
        }
        "maximize" => {
            let _ = if window.is_maximized().unwrap_or(false) { window.unmaximize() } else { window.maximize() };
        }
        _ => {}
    }
}

#[tauri::command]
fn window_drag(window: WebviewWindow) {
    if window.label() == "detail" || window.label() == "setup" {
        let _ = window.start_dragging();
    }
}

fn snap(value: i32, target: i32, range: i32) -> i32 {
    if (value - target).abs() < range { target } else { value }
}

#[tauri::command]
fn move_by(app: AppHandle, window: WebviewWindow, dx: f64, dy: f64) {
    let label = window.label().to_string();
    if (label != "widget" && label != "pill") || !dx.is_finite() || !dy.is_finite() {
        return;
    }
    if (label == "widget" && flag(&app, "lockPosition")) || (label == "pill" && docked(&app)) {
        return;
    }
    let scale = window.scale_factor().unwrap_or(1.0);
    let st = shared(&app);
    let mut drags = st.drags.lock().unwrap();
    let start = window.outer_position().map(|p| (p.x as f64, p.y as f64)).unwrap_or((0.0, 0.0));
    let d = drags.entry(label.clone()).or_insert(start);
    d.0 += dx * scale;
    d.1 += dy * scale;
    let (mut x, mut y) = (d.0.round() as i32, d.1.round() as i32);
    if label == "widget" && flag(&app, "snapToEdges") {
        if let Ok(size) = window.outer_size() {
            let (ax, ay, aw, ah, s) = work_area(&app, Some((x + size.width as i32 / 2, y + size.height as i32 / 2)));
            let (range, margin) = ((14.0 * s) as i32, (12.0 * s) as i32);
            x = snap(x, ax + margin, range);
            x = snap(x, ax + aw - margin - size.width as i32, range);
            y = snap(y, ay + margin, range);
            y = snap(y, ay + ah - margin - size.height as i32, range);
        }
    }
    let _ = window.set_position(PhysicalPosition::new(x, y));
}

#[tauri::command]
fn drag_end(app: AppHandle, window: WebviewWindow) {
    let label = window.label().to_string();
    if shared(&app).drags.lock().unwrap().remove(&label).is_none() {
        return;
    }
    if let Ok(p) = window.outer_position() {
        let key = if label == "widget" { "widgetPos" } else { "pillPos" };
        store(&app, |d| d[key] = json!({ "x": p.x, "y": p.y }));
    }
}

#[tauri::command]
fn set_content_size(app: AppHandle, window: WebviewWindow, width: f64, height: f64) {
    if !width.is_finite() || !height.is_finite() {
        return;
    }
    let scale = window.scale_factor().unwrap_or(1.0);
    let px = |v: f64, lo: f64, hi: f64| (v.ceil().clamp(lo, hi) * scale).round() as u32;
    let st = shared(&app);
    match window.label() {
        "widget" => {
            let next = (px(width, 140.0, 900.0), px(height, 60.0, 900.0));
            let Ok(current) = window.inner_size() else { return };
            if (current.width, current.height) == next {
                return;
            }
            st.sizes.lock().unwrap().insert("widget".into(), next);
            // A widget parked on the right half of the screen keeps its right edge when its width changes.
            if let Ok(p) = window.outer_position() {
                let (ax, _, aw, _, _) = work_area(&app, Some((p.x + current.width as i32 / 2, p.y)));
                let right_side = p.x + current.width as i32 / 2 > ax + aw / 2;
                if right_side && next.0 != current.width && !st.drags.lock().unwrap().contains_key("widget") {
                    let _ = window.set_position(PhysicalPosition::new(p.x + current.width as i32 - next.0 as i32, p.y));
                }
            }
            let _ = window.set_size(PhysicalSize::new(next.0, next.1));
        }
        "pill" => {
            let room = st.dock.lock().unwrap().0;
            let width = px(width, 80.0, if room > 0 { room as f64 } else { 360.0 });
            let previous = st.sizes.lock().unwrap().get("pill").copied().unwrap_or((0, (48.0 * scale) as u32));
            if previous.0 == width {
                return;
            }
            st.sizes.lock().unwrap().insert("pill".into(), (width, previous.1));
            fit_pill(&app);
        }
        "quick" => {
            let beside = st.quick.lock().unwrap().beside;
            let (_, _, _, room, _) = work_area(&app, Some((beside.0, beside.1)));
            let most = (room as f64 / scale - 16.0).max(200.0);
            let next = (px(width, 300.0, 420.0), px(height, 60.0, most));
            st.sizes.lock().unwrap().insert("quick".into(), next);
            let _ = window.set_size(PhysicalSize::new(next.0, next.1));
            show_quick(&app);
        }
        _ => {}
    }
}

#[tauri::command]
fn set_tray_icon(app: AppHandle, window: WebviewWindow, data_url: String) {
    use base64::Engine as _;
    if window.label() != "widget" {
        return;
    }
    let Some(encoded) = data_url.strip_prefix("data:image/png;base64,") else { return };
    let Ok(png) = base64::engine::general_purpose::STANDARD.decode(encoded) else { return };
    if png.len() > 200_000 {
        return;
    }
    *shared(&app).tray_number.lock().unwrap() = Some(png);
    apply_tray_image(&app);
}

#[tauri::command]
fn show_context_menu(app: AppHandle, window: WebviewWindow) {
    if window.label() != "widget" && window.label() != "pill" {
        return;
    }
    /* the docked strip is part of the taskbar, so it gets the taskbar's menu, not the widget's */
    let kind = if window.label() == "pill" && docked(&app) { MenuFor::Strip } else { MenuFor::Widget };
    if let Ok(menu) = build_menu(&app, kind) {
        let _ = window.popup_menu(&menu);
    }
}

/// The release build stops dead on an internal error, which would otherwise leave no trace.
/// Note the time, the version and where it happened in a file that never leaves this PC.
fn log_crashes(dir: &PathBuf, version: String) {
    let file = dir.join("crash.log");
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write;
        let start_over = std::fs::metadata(&file).is_ok_and(|m| m.len() > 64_000);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(!start_over).truncate(start_over).open(&file) {
            let _ = writeln!(f, "{} WeathaDock {version}: {info}", chrono::Utc::now().format("%Y-%m-%d %H:%M:%SZ"));
        }
    }));
}

/// Troubleshooting aid: when WEATHADOCK_LOG names a file, placement decisions and the station
/// behind the current conditions are appended to it.
pub(crate) fn trace(line: String) {
    if let Ok(path) = std::env::var("WEATHADOCK_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }
}

#[tauri::command]
fn get_bar(app: AppHandle) -> Value {
    shared(&app).bar.lock().unwrap().1.clone()
}

/// Whether the system keeps this app's notifications from showing (only known on a Mac).
#[tauri::command]
fn get_notices_blocked() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::check_notifications(); // it may have been changed since; the answer follows as an event
        macos::notifications_blocked()
    }
    #[cfg(not(target_os = "macos"))]
    false
}

/// Open the Weather Service's radar page for the selected place in the browser. The address comes
/// from the forecast and not from the page that asks.
#[tauri::command]
fn open_radar(app: AppHandle, window: WebviewWindow) {
    let url = shared(&app).weather.lock().unwrap()["radar"].as_str().unwrap_or("https://radar.weather.gov/").to_string();
    if window.label() == "quick" {
        close_quick(&app);
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("/usr/bin/open").arg(&url).spawn();
    #[cfg(windows)]
    win32::open_in_browser(&url);
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = url;
}

/// Open the system's own notification settings.
#[tauri::command]
fn open_notice_settings() {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("/usr/bin/open").arg("x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=app.weathadock.desktop").spawn();
}

fn dock_info(app: &AppHandle) -> Value {
    let (room, light) = *shared(app).dock.lock().unwrap();
    json!({ "room": room, "light": light })
}

#[tauri::command]
fn get_dock(app: AppHandle) -> Value {
    // Measure now: the strip's page can ask before the window has been placed for the first time.
    look_for_pill(&app);
    trace(format!("get_dock -> {}", dock_info(&app)));
    dock_info(&app)
}

#[tauri::command]
fn get_update_state(app: AppHandle) -> Value {
    app.state::<Updater>().public(&app)
}

#[tauri::command]
async fn check_for_updates(app: AppHandle) -> Value {
    let result = app.state::<Updater>().check(&app).await;
    update_tray(&app);
    result
}

#[tauri::command]
fn install_update(app: AppHandle) {
    start_update(&app);
}

fn start_update(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        app.state::<Updater>().update(&app).await;
        update_tray(&app); // still here: it failed
    });
}

#[tauri::command]
fn quit_cmd(app: AppHandle) {
    quit(&app);
}

// ---------------------------------------------------------------- lifecycle

fn main() {
    #[cfg(target_os = "macos")]
    {
        macos::wait_for_the_one_before();
        if macos::settle_into_applications() {
            return;
        }
    }
    let builder = tauri::Builder::default().plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| open_detail(app, "overview")));
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut app = builder
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
        .invoke_handler(tauri::generate_handler![
            get_state, get_settings, set_settings, get_locations, lookup_zip, add_location, remove_location,
            set_active_location, complete_setup, refresh_now, open_detail_cmd, take_pending_section, window_control,
            window_drag, move_by, drag_end, set_content_size, set_tray_icon, show_context_menu, get_bar, get_notices_blocked, open_notice_settings, open_radar, get_dock, get_update_state,
            check_for_updates, install_update, quit_cmd
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            #[cfg(target_os = "macos")]
            {
                macos::start_notifications(&handle);
                app.set_menu(macos::shortcuts(&handle)?)?;
            }
            let dir = app.path().app_config_dir()?;
            let _ = std::fs::create_dir_all(&dir);
            log_crashes(&dir, app.package_info().version.to_string());
            let data = load_settings(&dir, app.path().data_dir().ok());
            let cache = load_cache(&dir, &data);
            let loc = settings::active_location(&data);
            app.manage(Shared {
                dir,
                settings: Mutex::new(data),
                weather: Mutex::new(Value::Null),
                cache: Mutex::new(cache),
                refresh_lock: tokio::sync::Mutex::new(()),
                settings_file: Mutex::new(()),
                last_attempt: Mutex::new(0),
                last_alert_check: Mutex::new(0),
                failure: Mutex::new(None),
                partial: AtomicBool::new(false),
                drags: Mutex::new(HashMap::new()),
                sizes: Mutex::new(HashMap::new()),
                tray_number: Mutex::new(None),
                bar: Mutex::new((None, Value::Null)),
                others: Mutex::new(HashMap::new()),
                others_lock: tokio::sync::Mutex::new(()),
                announcing: Mutex::new(()),
                rain_told: Mutex::default(),
                dock: Mutex::new((0, false)),
                spot: Mutex::new(None),
                dock_home: Mutex::new(None),
                started: std::time::Instant::now(),
                pending_section: Mutex::new(None),
                quick: Mutex::new(Quick::default()),
                covered: Mutex::new(Covered::default()),
                quitting: AtomicBool::new(false),
            });
            app.manage(Net::new());
            app.manage(Updater::default());
            *shared(&handle).weather.lock().unwrap() = compose(&handle);
            store(&handle, |_| {}); // write migrated settings in the new location
            create_tray(&handle)?;
            present_bar(&handle);
            // Register (or clear) the start-with-Windows entry on every launch, so the default applies
            // without the switch ever being touched and the entry follows the app if its folder changes.
            apply_login_item(&handle);
            if loc.is_some() {
                start_app(&handle);
            } else {
                open_setup(&handle);
            }
            start_scheduler(&handle);
            start_turns(&handle);
            start_ticking(&handle);
            #[cfg(windows)]
            follow_taskbar(&handle);
            // Look for updates shortly after launch and then every six hours.
            let updates = handle.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(15)).await;
                loop {
                    updates.state::<Updater>().check(&updates).await;
                    update_tray(&updates);
                    tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while starting WeathaDock");
    // In the menu bar only. Set before the app starts running, or it shows up in the Dock first.
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    app.run(|app, event| {
        // Opened again (from Applications or Spotlight) while it is already running.
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = event {
            open_detail(app, "overview");
        }
        // A tray app keeps running when its windows close.
        if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
            if code.is_none() && !shared(app).quitting.load(Ordering::Relaxed) {
                api.prevent_exit();
            }
        }
    });
}
