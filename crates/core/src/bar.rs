//! What the menu bar (macOS) and the taskbar strip (Windows) show, and whose turn it is when the
//! person has picked several places to take turns there.

use serde_json::Value;

use crate::weather::{clock, offset_at, time_of};

/// How long each place stays before the next one takes its turn.
pub const TURN_MS: i64 = 10_000;

/// Room for the place's name, and for an alert's, in the menu bar.
const PLACE_CHARS: usize = 16;
const ALERT_CHARS: usize = 24;

/// The places that take turns, in the order of the list. Fewer than two are nothing to rotate.
pub fn rotation(data: &Value) -> Vec<Value> {
    let chosen = |zip: &Value| data["rotate"].as_array().is_some_and(|r| r.contains(zip));
    let places: Vec<Value> = data["locations"].as_array().into_iter().flatten().filter(|l| chosen(&l["zip"])).cloned().collect();
    if places.len() < 2 { Vec::new() } else { places }
}

/// Whose turn it is. It follows from the clock alone, so there is nothing to keep in step.
pub fn turn(count: usize, now: i64) -> usize {
    if count == 0 { 0 } else { now.div_euclid(TURN_MS).rem_euclid(count as i64) as usize }
}

fn text<'a>(v: &'a Value) -> Option<&'a str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// What to call `place` while it takes turns with the others: its town, or its ZIP code where the
/// town alone would not tell it from another one.
pub fn label(place: &Value, places: &[Value]) -> String {
    let zip = text(&place["zip"]).unwrap_or("");
    let Some(city) = text(&place["city"]) else { return zip.into() };
    let shared = places.iter().any(|p| p["zip"] != place["zip"] && text(&p["city"]).is_some_and(|c| c.eq_ignore_ascii_case(city)));
    if shared { zip.into() } else { city.into() }
}

fn shorten(s: &str, most: usize) -> String {
    if s.chars().count() <= most {
        return s.into();
    }
    let cut: String = s.chars().take(most - 1).collect();
    format!("{}…", cut.trim_end())
}

/// One reading of the menu bar item.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Name of the system symbol beside the text.
    pub symbol: &'static str,
    pub text: String,
    /// An alert is in effect; `Some(true)` when it is severe or extreme.
    pub alert: Option<bool>,
    /// Nothing current to show: the item steps back.
    pub dim: bool,
    /// Beside the reading, one over the other: the conditions, and today's high and low.
    pub lines: Vec<String>,
    /// When rain or snow starts or stops, with its symbol. An alert takes its place.
    pub hint: Option<(&'static str, String)>,
    /// The hours that follow, soonest first.
    pub hours: Vec<Hour>,
}

/// One of the upcoming hours beside the reading.
#[derive(Debug, Clone, PartialEq)]
pub struct Hour {
    pub symbol: &'static str,
    pub temp: String,
    /// The hour by the place's own clock, "9PM".
    pub label: String,
}

/// Whole degrees with a true minus sign, which sits level with the digits.
fn deg(v: &Value) -> Option<String> {
    v.as_i64().map(|t| format!("{t}°").replace('-', "\u{2212}"))
}

/// The hour of a time in `state`, "4 PM", by the clock of the place.
fn hour_of(state: &Value, ms: i64) -> String {
    let zone = state["location"]["timeZone"].as_str().unwrap_or("");
    let offset = state["utcOffset"].as_i64().unwrap_or(0) as i32;
    let known = state["hourly"].as_array().and_then(|h| time_of(h.first()?, "time")).unwrap_or(ms);
    clock(ms, offset_at(zone, offset, known, ms))
}

/// "Rain in 25 min", "Snow until 3 AM": the taskbar strip's words (`shortHint` in common.js).
fn hint(state: &Value) -> Option<(&'static str, String)> {
    let next = &state["nextPrecip"];
    let (symbol, word) = match next["kind"].as_str()? {
        "rain" => ("drop.fill", "Rain"),
        "snow" => ("snowflake", "Snow"),
        "mix" => ("cloud.sleet.fill", "Wintry mix"),
        "storm" => ("cloud.bolt.fill", "Storms"),
        _ => return None,
    };
    let starts = time_of(next, "startsAt").map(|t| hour_of(state, t));
    let minutes = next["minutesUntil"].as_f64();
    let when = if next["isNow"] == true {
        time_of(next, "endsAt").map_or("now".into(), |t| format!("until {}", hour_of(state, t)))
    } else if !next["chance"].is_null() {
        // From the hourly chance, not from minute-by-minute timing: no minute counts.
        starts.filter(|_| minutes.is_some_and(|m| m > 0.0)).map_or("likely".into(), |t| format!("around {t}"))
    } else if let Some(m) = minutes.filter(|m| *m <= 90.0) {
        format!("in {} min", m.round().max(1.0))
    } else {
        starts.map_or("soon".into(), |t| format!("at {t}"))
    };
    Some((symbol, format!("{word} {when}")))
}

/// The `most` hours after the present one. The first row of the forecast is the hour we are in.
fn hours(state: &Value, most: usize) -> Vec<Hour> {
    let rows = state["hourly"].as_array().map_or(&[][..], Vec::as_slice);
    rows.iter().skip(1).take(most).filter_map(|row| {
        let ms = time_of(row, "time")?;
        Some(Hour {
            symbol: symbol(row["icon"].as_str().unwrap_or(""), row["isDay"] != false),
            temp: deg(&row["temp"])?,
            label: hour_of(state, ms).replace(' ', ""),
        })
    }).collect()
}

/// The menu bar item for a weather state. `label` names the place while several take turns; an
/// alert's own words then stay out, so that the item keeps a steady, modest width.
/// `show` holds the choices made in Settings (`Settings.taskbar`).
pub fn item(state: &Value, label: Option<&str>, show: &Value) -> Item {
    let now = &state["current"];
    let worst = state["alerts"].as_array().and_then(|a| a.first());
    let temp = deg(&now["temp"]);
    let current = temp.is_some() && state["stale"] != true;
    let today = &state["today"];
    let mut lines = Vec::new();
    if temp.is_some() && show["condition"] == true {
        lines.extend(text(&now["condition"]).map(String::from));
    }
    if temp.is_some() && show["highLow"] == true {
        if let (Some(high), Some(low)) = (deg(&today["high"]).or(deg(&today["low"]).map(|_| "–".into())), deg(&today["low"]).or(Some("–".into()))) {
            lines.push(format!("H {high} · L {low}"));
        }
    }
    if label.is_some() && lines.len() == 2 {
        lines.remove(0); // the place's name takes the room, and the symbol tells the conditions
    }
    let mut parts: Vec<String> = label.map(|l| shorten(l, PLACE_CHARS)).into_iter().collect();
    parts.extend(temp.clone().or_else(|| label.map(|_| "–".to_string())));
    if let (Some(a), None) = (worst, label) {
        let words = text(&a["amount"]).or(text(&a["topic"])).or(text(&a["event"])).unwrap_or("Alert");
        parts.push(shorten(&words.replace("Thunderstorm", "T-Storm"), ALERT_CHARS));
    }
    Item {
        symbol: match worst {
            Some(_) => "exclamationmark.triangle.fill",
            None => symbol(now["icon"].as_str().unwrap_or(""), now["isDay"] != false),
        },
        text: parts.join(" "),
        alert: worst.map(|a| matches!(a["severity"].as_str(), Some("Extreme" | "Severe"))),
        dim: !current,
        lines,
        hint: hint(state).filter(|_| current && worst.is_none() && show["hint"] == true),
        hours: hours(state, show["hours"].as_u64().unwrap_or(0) as usize),
    }
}

fn symbol(icon: &str, day: bool) -> &'static str {
    match (icon, day) {
        ("clear" | "mostly-clear", true) => "sun.max.fill",
        ("clear" | "mostly-clear", false) => "moon.stars.fill",
        ("partly-cloudy", true) => "cloud.sun.fill",
        ("partly-cloudy", false) => "cloud.moon.fill",
        ("fog", _) => "cloud.fog.fill",
        ("drizzle", _) => "cloud.drizzle.fill",
        ("rain", _) => "cloud.rain.fill",
        ("heavy-rain", _) => "cloud.heavyrain.fill",
        ("thunderstorm", _) => "cloud.bolt.rain.fill",
        ("snow", _) => "cloud.snow.fill",
        ("sleet", _) => "cloud.sleet.fill",
        ("wind", _) => "wind",
        _ => "cloud.fill",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data(rotate: Value) -> Value {
        json!({ "rotate": rotate, "locations": [
            { "zip": "62701", "city": "Springfield" }, { "zip": "60601", "city": "Chicago" }, { "zip": "65801", "city": "Springfield" } ] })
    }

    #[test]
    fn only_the_chosen_places_take_turns() {
        let places = rotation(&data(json!(["60601", "62701", "99999"])));
        assert_eq!(places.iter().map(|p| p["zip"].as_str().unwrap()).collect::<Vec<_>>(), ["62701", "60601"]);
        assert!(rotation(&data(json!(["60601"]))).is_empty());
        assert!(rotation(&data(Value::Null)).is_empty());
        assert_eq!([0, 9_999, 10_000, 20_000].map(|t| turn(2, t)), [0, 0, 1, 0]);
        assert_eq!(turn(0, 5), 0);
    }

    #[test]
    fn two_towns_of_one_name_go_by_zip() {
        let places = rotation(&data(json!(["62701", "60601", "65801"])));
        assert_eq!(places.iter().map(|p| label(p, &places)).collect::<Vec<_>>(), ["62701", "Chicago", "65801"]);
    }

    #[test]
    fn the_item_reads_well() {
        let mut s = json!({ "current": { "temp": 72, "icon": "partly-cloudy", "isDay": false }, "alerts": [], "stale": false });
        assert_eq!(item(&s, None, &json!({ "hours": 0 })), Item { symbol: "cloud.moon.fill", text: "72°".into(), alert: None, dim: false, lines: vec![], hint: None, hours: vec![] });
        assert_eq!(item(&s, Some("Village of Long Names"), &json!({ "hours": 0 })).text, "Village of Long… 72°");
        s["alerts"] = json!([{ "event": "Severe Thunderstorm Warning", "severity": "Severe" }]);
        assert_eq!(item(&s, None, &json!({ "hours": 0 })).text, "72° Severe T-Storm Warning");
        assert_eq!(item(&s, None, &json!({ "hours": 0 })).alert, Some(true));
        assert_eq!(item(&s, Some("Chicago"), &json!({ "hours": 0 })).text, "Chicago 72°");
        s["alerts"][0]["amount"] = json!("Snow 4–8 in");
        assert_eq!(item(&s, None, &json!({ "hours": 0 })).text, "72° Snow 4–8 in");
        let none = item(&json!({ "status": "loading", "current": null }), None, &json!({ "hours": 0 }));
        assert_eq!((none.text.as_str(), none.symbol, none.dim), ("", "cloud.fill", true));
        assert_eq!(item(&Value::Null, Some("Chicago"), &json!({ "hours": 0 })).text, "Chicago –");
    }

    #[test]
    fn upcoming_hours_go_by_the_clock_of_the_place() {
        // Chicago falls back at 2 AM on November 1, 2026 (7:00 UTC): 1 AM comes twice.
        let row = |utc: &str, temp: i64, icon: &str| json!({ "time": format!("2026-11-01T{utc}:00:00.000Z"), "temp": temp, "icon": icon, "isDay": false });
        let s = json!({ "current": { "temp": 41 }, "utcOffset": -18_000, "location": { "timeZone": "America/Chicago" },
            "hourly": [row("05", 41, "clear"), row("06", 40, "clear"), row("07", 39, "rain"), row("08", -2, "snow")] });
        let got = item(&s, None, &json!({ "hours": 8 })).hours;
        assert_eq!(got.iter().map(|h| h.label.as_str()).collect::<Vec<_>>(), ["1AM", "1AM", "2AM"]);
        assert_eq!(got[2], Hour { symbol: "cloud.snow.fill", temp: "−2°".into(), label: "2AM".into() });
        assert_eq!(item(&s, None, &json!({ "hours": 2 })).hours.len(), 2);
        assert!(item(&s, None, &json!({ "hours": 0 })).hours.is_empty());
        assert!(item(&Value::Null, None, &json!({ "hours": 8 })).hours.is_empty());
    }

    #[test]
    fn the_words_follow_the_settings() {
        let mut s = json!({ "current": { "temp": 41, "condition": "Partly Cloudy" }, "today": { "high": 45, "low": -3 }, "stale": false, "alerts": [],
            "utcOffset": -18_000, "location": { "timeZone": "" },
            "nextPrecip": { "kind": "rain", "isNow": false, "startsAt": "2026-07-01T21:00:00.000Z", "endsAt": null, "minutesUntil": 25, "chance": null } });
        let all = json!({ "condition": true, "highLow": true, "hint": true, "hours": 0 });
        let got = item(&s, None, &all);
        assert_eq!(got.lines, ["Partly Cloudy", "H 45° · L −3°"]);
        assert_eq!(got.hint, Some(("drop.fill", "Rain in 25 min".into())));
        assert_eq!(item(&s, Some("Chicago"), &all).lines, ["H 45° · L −3°"]);
        let none = item(&s, None, &json!({ "hours": 0 }));
        assert!(none.lines.is_empty() && none.hint.is_none());
        let mut say = |key: &str, v: Value| { s["nextPrecip"][key] = v; item(&s, None, &all).hint.unwrap().1 };
        assert_eq!(say("minutesUntil", json!(120)), "Rain at 4 PM");
        assert_eq!(say("chance", json!(70)), "Rain around 4 PM");
        assert_eq!(say("startsAt", Value::Null), "Rain likely");
        assert_eq!(say("isNow", json!(true)), "Rain now");
        assert_eq!(say("endsAt", json!("2026-07-02T02:00:00.000Z")), "Rain until 9 PM");
        s["alerts"] = json!([{ "event": "Flood Watch" }]);
        assert!(item(&s, None, &all).hint.is_none());
        s["today"] = Value::Null;
        assert_eq!(item(&s, None, &all).lines, ["Partly Cloudy"]);
    }
}
