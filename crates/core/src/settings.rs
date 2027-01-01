//! Settings model: defaults, validation of changes coming from the windows, and migration of
//! settings written by earlier versions. Settings are plain JSON so the file stays readable.

use serde_json::{json, Map, Value};

const PUBLIC_KEYS: [&str; 20] = [
    "alertLevel", "quietHours", "rainNotices",
    "rotate",
    "glass", "layout", "widget", "widgetSet", "lockPosition", "snapToEdges", "widgetOnTop", "widgetOpacity",
    "coveredMode", "placement", "taskbar", "showWidget", "launchAtLogin", "alertNotifications", "refreshMinutes", "zip",
];
const SHOW_KEYS: [&str; 17] = [
    "location", "updated", "refresh", "icon", "temp", "condition", "highLow", "feelsLike", "incoming", "timeline",
    "hourly", "daily", "alerts", "wind", "humidity", "uv", "sun",
];

/// Everything the desktop widget can show and how it is arranged. Presets are instances of this.
pub fn widget_defaults() -> Value {
    json!({
        "orientation": "vertical", "size": "medium", "align": "left", "ink": "light", "hours": 6, "days": 5,
        "show": {
            "location": true, "updated": true, "refresh": true, "icon": true, "temp": true, "condition": true,
            "highLow": true, "feelsLike": true, "incoming": true, "timeline": true, "hourly": true, "daily": true,
            "alerts": true, "wind": false, "humidity": false, "uv": false, "sun": false,
        },
    })
}

pub fn defaults() -> Value {
    json!({
        "version": 4,
        "locations": [], "activeZip": null,
        "rotate": [],               // zips of the places that take turns on the taskbar or in the menu bar
        "glass": "none",            // widget style: none (fully transparent) | clear (tinted) | frosted
        "layout": "full",           // preset the widget started from, or "custom"
        "widget": widget_defaults(),
        "widgetSet": false,         // false until a widget config has been chosen (lets v1 layouts migrate)
        "placement": "desktop",     // where the weather lives: desktop widget | docked on the taskbar
        "taskbar": taskbar_defaults(), // what the docked taskbar strip, or the Mac's menu bar, shows
        "coveredMode": "tray",      // while apps cover the widget: tray temperature | taskbar pill
        "showWidget": true, "lockPosition": false, "snapToEdges": true, "widgetOnTop": false, "widgetOpacity": 100,
        "launchAtLogin": true, "alertNotifications": true, "refreshMinutes": 10,
        "alertLevel": "all",        // which alerts are announced: all | warnings
        "quietHours": quiet_defaults(), // when only warnings are announced, by the computer's clock
        "rainNotices": false,       // announce rain or snow about a quarter of an hour ahead
        "widgetPos": null, "pillPos": null, "detailBounds": null, "notifiedAlerts": [],
    })
}

fn quiet_defaults() -> Value {
    json!({ "on": false, "from": 22, "to": 7 })
}

fn sanitize_quiet(input: &Value, base: &Value) -> Value {
    let mut out = quiet_defaults();
    for from in [base, input] {
        if let Some(on) = from["on"].as_bool() {
            out["on"] = json!(on);
        }
        for key in ["from", "to"] {
            if let Some(hour) = from[key].as_u64().filter(|h| *h < 24) {
                out[key] = json!(hour);
            }
        }
    }
    out
}

/// Whether the quiet hours are on at `hour` (0 to 23, by the computer's clock).
pub fn quiet_at(data: &Value, hour: u32) -> bool {
    let q = sanitize_quiet(&data["quietHours"], &Value::Null);
    let (from, to, hour) = (q["from"].as_u64(), q["to"].as_u64(), Some(hour as u64));
    q["on"] == true && if from <= to { from <= hour && hour < to } else { hour >= from || hour < to }
}

fn one_of(v: &Value, allowed: &[Value]) -> Option<Value> {
    allowed.iter().find(|a| *a == v).cloned()
}

pub fn sanitize_widget(input: &Value, base: &Value) -> Value {
    let mut out = if base.is_object() { base.clone() } else { widget_defaults() };
    let enums: [(&str, Vec<Value>); 6] = [
        ("orientation", vec![json!("vertical"), json!("horizontal")]),
        ("size", vec![json!("small"), json!("medium"), json!("large"), json!("xlarge")]),
        ("align", vec![json!("left"), json!("center"), json!("right")]),
        ("ink", vec![json!("light"), json!("dark")]),
        ("hours", vec![json!(4), json!(6), json!(8), json!(12)]),
        ("days", vec![json!(3), json!(5), json!(7)]),
    ];
    for (key, allowed) in enums {
        if let Some(v) = one_of(&input[key], &allowed) {
            out[key] = v;
        }
    }
    if !out["show"].is_object() {
        out["show"] = widget_defaults()["show"].clone();
    }
    for key in SHOW_KEYS {
        if let Some(b) = input["show"][key].as_bool() {
            out["show"][key] = json!(b);
        }
    }
    out
}

/// What the docked taskbar strip shows, or the Mac's menu bar. The choices are the same on both. A
/// menu bar is shared with the menus of the app in front, so there the conditions and the high and
/// low start switched off.
pub fn taskbar_defaults() -> Value {
    strip_defaults(cfg!(target_os = "macos"))
}

fn strip_defaults(mac: bool) -> Value {
    json!({ "condition": !mac, "highLow": !mac, "hint": true, "hours": 8 })
}

/// Merge a (possibly partial or hand-edited) taskbar strip config over `current`.
pub fn sanitize_taskbar(input: &Value, current: &Value) -> Value {
    let fallback = taskbar_defaults();
    let mut out = Map::new();
    for key in ["condition", "highLow", "hint"] {
        let v = input[key].as_bool().or(current[key].as_bool()).or(fallback[key].as_bool()).unwrap_or(true);
        out.insert(key.to_string(), json!(v));
    }
    let hours = [&input["hours"], &current["hours"]].into_iter().find_map(|v| v.as_i64().filter(|n| [0, 2, 4, 6, 8].contains(n))).unwrap_or(8);
    out.insert("hours".into(), json!(hours));
    Value::Object(out)
}

/// Keep only the valid parts of a settings change sent by a window.
pub fn sanitize_patch(patch: &Value, current: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let mut pick = |key: &str, allowed: &[Value]| {
        if let Some(v) = one_of(&patch[key], allowed) {
            out.insert(key.to_string(), v);
        }
    };
    pick("glass", &[json!("none"), json!("clear"), json!("frosted")]);
    pick("coveredMode", &[json!("taskbar"), json!("tray")]);
    pick("placement", &[json!("desktop"), json!("taskbar")]);
    pick("refreshMinutes", &[json!(5), json!(10), json!(15), json!(30)]);
    pick("alertLevel", &[json!("all"), json!("warnings")]);
    for key in ["showWidget", "launchAtLogin", "alertNotifications", "rainNotices", "lockPosition", "snapToEdges", "widgetOnTop"] {
        if let Some(b) = patch[key].as_bool() {
            out.insert(key.to_string(), json!(b));
        }
    }
    if let Some(n) = patch["widgetOpacity"].as_f64().filter(|n| n.is_finite()) {
        out.insert("widgetOpacity".into(), json!(n.round().clamp(30.0, 100.0) as i64));
    }
    if let Some(s) = patch["layout"].as_str() {
        if !s.is_empty() && s.len() <= 24 && s.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
            out.insert("layout".into(), json!(s));
        }
    }
    if let Some(list) = patch["rotate"].as_array() {
        // Only places that are in the list, each once, in the order of the list.
        let known = current["locations"].as_array().into_iter().flatten().map(|l| &l["zip"]);
        out.insert("rotate".into(), json!(known.filter(|zip| list.contains(zip)).collect::<Vec<_>>()));
    }
    if patch["quietHours"].is_object() {
        out.insert("quietHours".into(), sanitize_quiet(&patch["quietHours"], &current["quietHours"]));
    }
    if patch["taskbar"].is_object() {
        out.insert("taskbar".into(), sanitize_taskbar(&patch["taskbar"], &current["taskbar"]));
    }
    if patch["widget"].is_object() {
        out.insert("widget".into(), sanitize_widget(&patch["widget"], &current["widget"]));
        out.insert("widgetSet".into(), json!(true));
    }
    out
}

/// A stored place is usable only with a 5-digit zip and real coordinates.
fn valid_place(place: &Value) -> bool {
    let zip = place["zip"].as_str().unwrap_or("");
    let within = |key: &str, limit: f64| place[key].as_f64().is_some_and(|v| v.abs() <= limit);
    zip.len() == 5 && zip.bytes().all(|b| b.is_ascii_digit()) && within("lat", 90.0) && within("lon", 180.0)
}

/// Merge a stored settings file over the defaults and bring older formats up to date.
pub fn load(stored: Option<Value>) -> Value {
    load_on(cfg!(target_os = "macos"), stored)
}

fn load_on(mac: bool, stored: Option<Value>) -> Value {
    let mut data = defaults();
    let Some(Value::Object(stored)) = stored else { return data };
    let had_single_location = stored.contains_key("location"); // the very first preview build
    let had_widget = stored.contains_key("widget");
    let version = stored.get("version").and_then(Value::as_i64).unwrap_or(0);
    for (k, v) in &stored {
        data[k.as_str()] = v.clone();
    }
    if !data["locations"].is_array() {
        data["locations"] = json!([]);
    }
    if had_single_location {
        if data["locations"].as_array().map_or(true, Vec::is_empty) && data["location"].is_object() {
            data["activeZip"] = data["location"]["zip"].clone();
            data["locations"] = json!([data["location"].clone()]);
        }
        data["glass"] = json!("none");
        data["coveredMode"] = json!("tray");
    }
    // A place without coordinates would be looked up at latitude 0, longitude 0 and shown
    // under the city's name. Without any usable place the app asks for one again.
    if let Some(list) = data["locations"].as_array_mut() {
        list.retain(valid_place);
        list.truncate(12);
    }
    if let Some(o) = data.as_object_mut() {
        o.remove("location");
        o.remove("zip");
        o.remove("lastSeenVersion");
        o.remove("mouseBattery"); // removed in 1.1.29
        // Up to 1.1.31 the Mac had the hours alone, and the strip's choices stood unused in its file.
        if let (Some(hours), true) = (o.remove("menuBarHours"), mac) {
            let mut strip = strip_defaults(mac);
            strip["hours"] = hours;
            o.insert("taskbar".into(), strip);
        }
        // Up to 1.1.33 a Mac started without the timing of rain and snow; it is worth its room.
        if mac && version < 4 && o["taskbar"].is_object() {
            o["taskbar"]["hint"] = json!(true);
        }
    }
    data["widget"] = sanitize_widget(&data["widget"].clone(), &widget_defaults());
    data["taskbar"] = sanitize_taskbar(&data["taskbar"].clone(), &taskbar_defaults());
    if !had_widget {
        data["widgetSet"] = json!(false);
    }
    // Re-validate everything else so a hand-edited file cannot put the app in a bad state.
    let clean = sanitize_patch(&data.clone(), &data);
    let fallback = defaults();
    for key in ["glass", "coveredMode", "placement", "refreshMinutes", "showWidget", "launchAtLogin", "alertNotifications",
        "alertLevel", "quietHours", "rainNotices", "lockPosition", "snapToEdges", "widgetOnTop", "widgetOpacity", "layout", "rotate"] {
        data[key] = clean.get(key).cloned().unwrap_or_else(|| fallback[key].clone());
    }
    if !data["notifiedAlerts"].is_array() {
        data["notifiedAlerts"] = json!([]);
    }
    data["version"] = json!(4);
    data
}

pub fn active_location(data: &Value) -> Option<Value> {
    let list = data["locations"].as_array()?;
    list.iter().find(|l| l["zip"] == data["activeZip"]).or(list.first()).cloned()
}

pub fn active_zip(data: &Value) -> Option<String> {
    active_location(data).and_then(|l| l["zip"].as_str().map(String::from))
}

pub fn public_settings(data: &Value) -> Value {
    let mut out = Map::new();
    for key in PUBLIC_KEYS {
        out.insert(key.to_string(), if key == "zip" { json!(active_zip(data)) } else { data[key].clone() });
    }
    Value::Object(out)
}

pub fn public_locations(data: &Value) -> Value {
    let places: Vec<Value> = data["locations"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| json!({ "zip": l["zip"], "city": l["city"], "state": l["state"] }))
        .collect();
    json!({ "locations": places, "activeZip": active_zip(data) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_first_preview_settings() {
        let old = json!({ "zip": "62701", "location": { "zip": "62701", "city": "Springfield", "state": "IL", "lat": 1.0, "lon": 2.0 },
            "glass": "clear", "coveredMode": "taskbar", "layout": "wide" });
        let d = load(Some(old));
        assert_eq!(d["glass"], "none");
        assert_eq!(d["coveredMode"], "tray");
        assert_eq!(active_zip(&d).as_deref(), Some("62701"));
        assert_eq!(d["layout"], "wide");
        assert_eq!(d["widgetSet"], false);
        assert!(d.get("location").is_none());
        assert_eq!(public_locations(&d)["locations"][0]["city"], "Springfield");
    }

    #[test]
    fn rotates_only_known_places() {
        let place = |zip: &str| json!({ "zip": zip, "city": "Springfield", "state": "IL", "lat": 1.0, "lon": 2.0 });
        let d = load(Some(json!({ "locations": [place("62701"), place("62702")], "rotate": ["62702", "10001", "62701", 5] })));
        assert_eq!(d["rotate"], json!(["62701", "62702"]));
        assert_eq!(sanitize_patch(&json!({ "rotate": ["62702"] }), &d)["rotate"], json!(["62702"]));
        assert_eq!(load(Some(json!({ "rotate": "all" })))["rotate"], json!([]));
        assert_eq!(public_settings(&d)["rotate"], json!(["62701", "62702"]));
    }

    #[test]
    fn rejects_bad_values() {
        let d = load(Some(json!({ "glass": "neon", "refreshMinutes": 1, "widgetOpacity": 5, "widget": { "size": "huge", "show": { "daily": false, "evil": true } } })));
        assert_eq!(d["glass"], "none");
        assert_eq!(d["refreshMinutes"], 10);
        assert_eq!(d["widgetOpacity"], 30);
        assert_eq!(d["widget"]["size"], "medium");
        assert_eq!(d["widget"]["show"]["daily"], false);
        assert!(d["widget"]["show"].get("evil").is_none());
    }

    #[test]
    fn drops_the_removed_mouse_battery_setting() {
        let d = load(Some(json!({ "mouseBattery": true, "refreshMinutes": 15 })));
        assert!(d.get("mouseBattery").is_none());
        assert_eq!(d["refreshMinutes"], 15);
        assert!(sanitize_patch(&json!({ "mouseBattery": true }), &d).is_empty());
    }

    #[test]
    fn keeps_only_places_that_can_be_looked_up() {
        let place = |zip: Value, lat: Value, lon: Value| json!({ "zip": zip, "city": "Springfield", "state": "IL", "lat": lat, "lon": lon });
        let d = load(Some(json!({ "activeZip": "00000", "notifiedAlerts": [{ "id": "a", "event": "Wind Advisory", "severity": "Minor" }, "b"], "locations": [
            place(json!("62701"), json!(39.8), json!(-89.65)), place(json!("62702"), json!(null), json!(-89.6)), place(json!("627"), json!(39.8), json!(-89.6)),
            place(json!(62703), json!(39.8), json!(-89.6)), place(json!("62704"), json!("39.8"), json!(-89.6)), place(json!("62705"), json!(239.8), json!(-89.6)),
            json!("62706"), json!(null),
        ] })));
        assert_eq!(public_locations(&d)["locations"], json!([{ "zip": "62701", "city": "Springfield", "state": "IL" }]));
        assert_eq!(active_zip(&d).as_deref(), Some("62701"));
        assert_eq!(d["notifiedAlerts"].as_array().map(Vec::len), Some(2), "the record of announced alerts is kept as written");
        let none = load(Some(json!({ "locations": [place(json!("62702"), json!(null), json!(null))] })));
        assert!(active_location(&none).is_none(), "with no usable place the app asks for one again");
    }

    #[test]
    fn widget_patch_merges_over_current() {
        let d = load(None);
        let p = sanitize_patch(&json!({ "layout": "custom", "widget": { "orientation": "horizontal", "show": { "hourly": false } } }), &d);
        assert_eq!(p["widget"]["orientation"], "horizontal");
        assert_eq!(p["widget"]["show"]["hourly"], false);
        assert_eq!(p["widget"]["show"]["temp"], true);
        assert_eq!(p["widgetSet"], true);
        assert_eq!(p["layout"], "custom");
    }

    #[test]
    fn taskbar_strip_config_is_merged_and_validated() {
        let d = load(Some(json!({ "taskbar": { "hours": 9, "hint": false } })));
        assert_eq!(d["taskbar"], json!({ "condition": true, "highLow": true, "hint": false, "hours": 8 }));
        let p = sanitize_patch(&json!({ "taskbar": { "hours": 6 } }), &d);
        assert_eq!(p["taskbar"], json!({ "condition": true, "highLow": true, "hint": false, "hours": 6 }));
    }

    #[test]
    fn the_hours_of_the_first_mac_versions_are_kept() {
        let old = json!({ "menuBarHours": 4, "taskbar": { "condition": true, "highLow": true, "hint": true, "hours": 6 } });
        let mac = load_on(true, Some(old.clone()));
        assert_eq!(mac["taskbar"], json!({ "condition": false, "highLow": false, "hint": true, "hours": 4 }));
        assert!(mac.get("menuBarHours").is_none());
        assert_eq!(load_on(false, Some(old.clone()))["taskbar"], old["taskbar"]);
    }

    #[test]
    fn rain_timing_is_switched_on_once_on_a_mac() {
        let off = json!({ "version": 3, "taskbar": { "condition": false, "highLow": true, "hint": false, "hours": 6 } });
        let mut mac = load_on(true, Some(off.clone()));
        assert_eq!(mac["taskbar"], json!({ "condition": false, "highLow": true, "hint": true, "hours": 6 }));
        mac["taskbar"]["hint"] = json!(false);
        assert_eq!(load_on(true, Some(mac))["taskbar"]["hint"], false, "the choice made afterwards stays");
        assert_eq!(load_on(false, Some(off))["taskbar"]["hint"], false);
    }

    #[test]
    fn quiet_hours_cross_midnight() {
        let q = |from: u32, to: u32| json!({ "quietHours": { "on": true, "from": from, "to": to } });
        let hours = |d: &Value| (0..24).filter(|h| quiet_at(d, *h)).collect::<Vec<u32>>();
        assert_eq!(hours(&q(22, 7)), [0, 1, 2, 3, 4, 5, 6, 22, 23]);
        assert_eq!(hours(&q(1, 4)), [1, 2, 3]);
        assert!(hours(&q(5, 5)).is_empty() && hours(&defaults()).is_empty() && hours(&json!({})).is_empty());
        let d = load(Some(json!({ "quietHours": { "on": true, "from": 99 }, "alertLevel": "none", "rainNotices": true })));
        assert_eq!((&d["quietHours"], &d["alertLevel"], &d["rainNotices"]), (&json!({ "on": true, "from": 22, "to": 7 }), &json!("all"), &json!(true)));
        assert_eq!(sanitize_patch(&json!({ "quietHours": { "to": 6 } }), &d)["quietHours"], json!({ "on": true, "from": 22, "to": 6 }));
    }
}
