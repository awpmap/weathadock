//! What the menu bar (macOS) and the taskbar strip (Windows) show, and whose turn it is when the
//! person has picked several places to take turns there.

use serde_json::Value;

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
}

/// The menu bar item for a weather state. `label` names the place while several take turns; an
/// alert's own words then stay out, so that the item keeps a steady, modest width.
pub fn item(state: &Value, label: Option<&str>) -> Item {
    let now = &state["current"];
    let worst = state["alerts"].as_array().and_then(|a| a.first());
    let temp = now["temp"].as_i64().map(|t| format!("{t}°"));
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
        dim: temp.is_none() || state["stale"] == true,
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
        assert_eq!(item(&s, None), Item { symbol: "cloud.moon.fill", text: "72°".into(), alert: None, dim: false });
        assert_eq!(item(&s, Some("Village of Long Names")).text, "Village of Long… 72°");
        s["alerts"] = json!([{ "event": "Severe Thunderstorm Warning", "severity": "Severe" }]);
        assert_eq!(item(&s, None).text, "72° Severe T-Storm Warning");
        assert_eq!(item(&s, None).alert, Some(true));
        assert_eq!(item(&s, Some("Chicago")).text, "Chicago 72°");
        s["alerts"][0]["amount"] = json!("Snow 4–8 in");
        assert_eq!(item(&s, None).text, "72° Snow 4–8 in");
        let none = item(&json!({ "status": "loading", "current": null }), None);
        assert_eq!((none.text.as_str(), none.symbol, none.dim), ("", "cloud.fill", true));
        assert_eq!(item(&Value::Null, Some("Chicago")).text, "Chicago –");
    }
}
