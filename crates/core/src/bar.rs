//! What the menu bar (macOS) and the taskbar strip (Windows) show, and whose turn it is when the
//! person has picked several places to take turns there.

use serde_json::{json, Value};

use crate::weather::{alert_step, clock, local, minutes_shown, offset_at, time_of, with_intensity};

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

/// A warning for something that strikes within minutes and is over within the hour or so.
fn strikes(alert: &Value) -> bool {
    let event = alert["event"].as_str().unwrap_or("").to_lowercase();
    ["tornado", "severe thunderstorm", "flash flood", "extreme wind", "snow squall"].iter().any(|e| event.contains(e))
}

/// Whether a place has such a warning in effect at `now`. Its turn then does not end: ten seconds in
/// thirty is not enough for a tornado.
pub fn urgent(state: &Value, now: i64) -> bool {
    state["alerts"].as_array().into_iter().flatten().any(|a| strikes(a) && alert_step(a, now) == 0 && time_of(a, "ends").or(time_of(a, "expires")).map_or(true, |end| end > now))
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

/// The alert on the strip or in the menu bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    /// "Winter Weather Advisory", or what a statement is about ("Patchy dense fog").
    pub lead: String,
    /// What it expects and until when: "Snow 2–4 in · until 6 AM", "Until 4:45 PM".
    pub sub: String,
    pub severity: String,
    /// How many more alerts there are.
    pub more: usize,
    /// Only its badge is shown: something else is more pressing just now.
    pub badge: bool,
}

impl Alert {
    pub fn severe(&self) -> bool {
        matches!(self.severity.as_str(), "Extreme" | "Severe")
    }
}

/// What the strip says besides the temperature and the hours, in words. The same on Windows, where
/// `pill.js` draws it, and on a Mac.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Strip {
    /// "Snow"
    pub top: String,
    /// "feels −31°", when that is far from the temperature.
    pub feels: String,
    /// "H 57° · L 44°", or from the evening on "Low 44° · Tmrw 52°".
    pub below: String,
    /// The same in fewer characters, for when there is little room.
    pub below_short: String,
    pub alert: Option<Alert>,
    /// Kind ("rain", "snow", "mix", "storm", or "unchecked") and words.
    pub hint: Option<(String, String)>,
}

impl Strip {
    pub fn to_json(&self) -> Value {
        json!({
            "top": self.top, "feels": self.feels, "below": self.below, "belowShort": self.below_short,
            "alert": self.alert.as_ref().map(|a| json!({ "lead": a.lead, "sub": a.sub, "severity": a.severity, "more": a.more, "badge": a.badge })),
            "hint": self.hint.as_ref().map(|(kind, text)| json!({ "kind": kind, "text": text })),
        })
    }
}

/// One reading of the menu bar item.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Name of the system symbol beside the text.
    pub symbol: &'static str,
    pub text: String,
    pub alert: Option<Alert>,
    /// Nothing current to show: the item steps back.
    pub dim: bool,
    /// Beside the reading, one over the other: the conditions, and today's high and low.
    pub lines: Vec<String>,
    /// When rain or snow starts or stops, with its symbol, or that alerts could not be checked.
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

/// The offset from UTC in force at `ms` at the place.
fn offset_of(state: &Value, ms: i64) -> i32 {
    let zone = state["location"]["timeZone"].as_str().unwrap_or("");
    let offset = state["utcOffset"].as_i64().unwrap_or(0) as i32;
    let known = state["hourly"].as_array().and_then(|h| time_of(h.first()?, "time")).unwrap_or(ms);
    offset_at(zone, offset, known, ms)
}

/// A time in `state`, "4 PM" or "4:15 PM", by the clock of the place.
fn hour_of(state: &Value, ms: i64) -> String {
    clock(ms, offset_of(state, ms))
}

/// The same with its day when that is not today: "Thu 6 PM".
fn day_hour(state: &Value, ms: i64, now: i64) -> String {
    let (then, today) = (local(ms, offset_of(state, ms)), local(now, offset_of(state, now)));
    let day = if then.date_naive() == today.date_naive() { String::new() } else { format!("{} ", then.format("%a")) };
    format!("{day}{}", hour_of(state, ms))
}

/// A chance below this is left off the strip: it is in view all day, and one in five is no news.
const CHANCE_ON_STRIP: f64 = 30.0;
/// Rain or snow this close (in minutes) comes before a lesser alert.
const SOON: f64 = 90.0;
/// Closer than this it is counted down, as the headline does.
const COUNTED: f64 = 60.0;
/// A warning with longer than this to run is not what matters in the next hour.
const LONG_MS: i64 = 12 * 3_600_000;
/// How far apart the air temperature and what it feels like have to be to mention it.
const FEELS_FAR: i64 = 10;

/// "Rain in 25 min", "Snow until 3:15 AM", "Rain likely 5 PM", with whether it is close at hand.
fn rain(state: &Value) -> Option<(String, String, bool)> {
    let next = &state["nextPrecip"];
    let kind = next["kind"].as_str()?;
    let name = |kind: &str| match kind {
        "rain" => Some("Rain"),
        "snow" => Some("Snow"),
        "mix" => Some("Wintry mix"),
        "storm" => Some("Storms"),
        _ => None,
    };
    let word = with_intensity(next["intensity"].as_str(), name(kind)?);
    let again = time_of(next, "resumesAt").zip(next["resumesKind"].as_str()).filter(|_| next["isNow"] == true);
    let now = next["isNow"] == true;
    let minutes = next["minutesUntil"].as_f64();
    let starts = time_of(next, "startsAt").map(|t| hour_of(state, t));
    // From the hourly chance alone there is no time to count down to.
    let at = |said: String| match &starts {
        Some(t) if minutes.is_some_and(|m| m > 0.0) => format!("{said} {t}"),
        _ => said,
    };
    let text = match next["certainty"].as_str() {
        Some("chance") if next["chance"].as_f64().is_some_and(|c| c < CHANCE_ON_STRIP) => return None,
        Some("chance") => at(format!("Chance of {}", word.to_lowercase())),
        Some("likely") => at(format!("{word} likely")),
        Some("possible") => at(format!("{} possible", name(kind)?)),
        // It pauses, and does not end: what comes next is the news, or that there is more to come.
        _ if again.is_some() => match again {
            Some((t, k)) if k != kind => format!("{} at {}", name(k)?, hour_of(state, t)),
            _ => format!("{} on and off", name(kind)?),
        },
        _ if now => time_of(next, "endsAt").map_or_else(|| format!("{word} now"), |t| format!("{word} until {}", hour_of(state, t))),
        _ => match minutes.filter(|m| minutes_shown(*m) < COUNTED as i64) {
            Some(m) => format!("{word} in {} min", minutes_shown(m)),
            None => starts.as_ref().map_or_else(|| format!("{word} soon"), |t| format!("{word} at {t}")),
        },
    };
    let soon = matches!(next["certainty"].as_str(), None | Some("timed")) && (now || minutes.is_some_and(|m| m <= SOON));
    Some((kind.into(), text, soon))
}

/// "Special Weather Statement" -> "Special statement": what stands under a statement's topic.
fn kind_of(event: &str) -> String {
    let event = event.replace(" Weather ", " ");
    let mut words = event.split_whitespace();
    let first = words.next().unwrap_or("").to_string();
    words.fold(first, |said, w| format!("{said} {}", w.to_lowercase()))
}

fn alert(state: &Value, a: &Value, more: usize, now: i64) -> Alert {
    let event = text(&a["event"]).unwrap_or("Alert");
    let topic = text(&a["topic"]);
    let onset = time_of(a, "onset").filter(|t| *t > now + 10 * 60_000);
    let ends = time_of(a, "ends").filter(|t| *t > now);
    let when = match (onset, ends) {
        (Some(t), _) => format!("from {}", day_hour(state, t, now)),
        (None, Some(t)) => format!("until {}", day_hour(state, t, now)),
        (None, None) => String::new(),
    };
    let about = text(&a["amount"]).map(String::from).or(topic.map(|_| kind_of(event))).unwrap_or_default();
    let sub = match (about.is_empty(), when.is_empty()) {
        (false, false) => format!("{about} · {when}"),
        (false, true) => about,
        // On its own it starts the line.
        (true, _) => when.replacen("from", "From", 1).replacen("until", "Until", 1),
    };
    Alert {
        lead: topic.unwrap_or(event).replace("Thunderstorm", "T-Storm"),
        sub,
        severity: text(&a["severity"]).unwrap_or("Unknown").into(),
        more,
        badge: false,
    }
}

/// What the strip says in words about `state` at `now`. `show` holds the choices made in Settings
/// (`Settings.taskbar`).
///
/// There is room for one message, and it goes to whatever matters most: a warning; rain or snow
/// about to start, or falling; a warning that is for later or lasts for days; an advisory in effect; that alerts could not be checked; rain or
/// snow later on; a watch. An alert that gives way keeps its badge.
pub fn strip(state: &Value, show: &Value, now: i64) -> Strip {
    let current = &state["current"];
    let Some(temp) = current["temp"].as_i64() else { return Strip::default() };
    let fresh = state["stale"] != true;
    let mut out = Strip::default();
    if show["condition"] == true {
        out.top = text(&current["condition"]).unwrap_or("").into();
        let room = (1..=18).contains(&out.top.chars().count()); // no line holds more than that and this
        let feels = current["feelsLike"].as_i64().filter(|f| fresh && room && (f - temp).abs() >= FEELS_FAR);
        out.feels = feels.and_then(|f| deg(&json!(f))).map(|f| format!("feels {f}")).unwrap_or_default();
    }
    if show["highLow"] == true {
        let today = &state["today"];
        let (high, low) = (deg(&today["high"]), deg(&today["low"]));
        if high.is_some() || low.is_some() {
            let dash = || "–".to_string();
            out.below_short = format!("H {} · L {}", high.unwrap_or_else(dash), low.clone().unwrap_or_else(dash));
        }
        out.below = out.below_short.clone();
        // From six in the evening today's high is over: tonight's low and tomorrow's high tell more.
        if let Some((low, tomorrow)) = low.zip(evening(state, now)) {
            out.below_short = format!("Low {low}");
            out.below = format!("Low {low} · Tmrw {tomorrow}");
        }
    }
    let alerts = state["alerts"].as_array().map_or(&[][..], Vec::as_slice);
    let step = alerts.first().map(|a| alert_step(a, now));
    out.alert = alerts.first().map(|a| alert(state, a, alerts.len() - 1, now));
    let coming = rain(state).filter(|_| fresh && show["hint"] == true);
    // An advisory that says how much is falling tells more than "Snow until 3 AM".
    let told = state["nextPrecip"]["isNow"] == true && alerts.first().is_some_and(|a| text(&a["amount"]).is_some());
    let soon = coming.as_ref().is_some_and(|c| c.2) && !(told && step == Some(3));
    // A river flood warning can last for days, and a storm warning is out a day ahead. Neither is
    // news for the next hour; the alert keeps its badge.
    let waits = alerts.first().is_some_and(|a| !strikes(a) && (step == Some(2) || step == Some(0) && time_of(a, "ends").is_some_and(|t| t - now > LONG_MS)));
    out.hint = match step {
        Some(0..=2) if !(waits && soon) => None,
        _ if soon => coming,
        Some(3) => None,
        _ if fresh && state["status"] == "ok" && state["sources"]["alerts"] == false => Some(("unchecked".into(), "Alerts not checked".into(), false)),
        _ => coming,
    }
    .map(|(kind, text, _)| (kind, text));
    if let (Some(a), true) = (&mut out.alert, out.hint.is_some()) {
        a.badge = true;
    }
    out
}

/// Tomorrow's high, once it is six in the evening.
fn evening(state: &Value, now: i64) -> Option<String> {
    use chrono::{Days, Timelike};
    let today = local(now, offset_of(state, now));
    let tomorrow = today.date_naive().checked_add_days(Days::new(1))?.to_string();
    let day = state["daily"].as_array()?.iter().find(|d| d["date"] == tomorrow.as_str())?;
    (today.hour() >= 18).then_some(deg(&day["high"])?)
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

/// The menu bar item for a weather state at `now`. `label` names the place while several take
/// turns; an alert other than a warning in effect then shows its badge alone, so that the item keeps
/// a steady, modest width.
pub fn item(state: &Value, label: Option<&str>, show: &Value, now: i64) -> Item {
    let current = &state["current"];
    let temp = deg(&current["temp"]);
    let said = strip(state, show, now);
    let conditions = [said.top.as_str(), said.feels.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    let mut lines: Vec<String> = [conditions, said.below].into_iter().filter(|s| !s.is_empty()).collect();
    if label.is_some() && lines.len() == 2 {
        lines.remove(0); // the place's name takes the room, and the symbol tells the conditions
    }
    let dim = temp.is_none() || state["stale"] == true;
    // Old data says how old it is, in the place of the words about it, as on Windows.
    if let Some(at) = time_of(state, "updatedAt").filter(|_| state["stale"] == true && !lines.is_empty()) {
        lines = vec![format!("As of {}", day_hour(state, at, now))];
    }
    let none = if state["status"] == "error" { Some("Weather unavailable".to_string()) } else { label.map(|_| "–".to_string()) };
    let text: Vec<String> = label.map(|l| shorten(l, PLACE_CHARS)).into_iter().chain(temp.or(none)).collect();
    let act = state["alerts"][0].is_object() && alert_step(&state["alerts"][0], now) == 0;
    Item {
        symbol: symbol(current["icon"].as_str().unwrap_or(""), current["isDay"] != false),
        text: text.join(" "),
        alert: said.alert.map(|a| Alert { lead: shorten(&a.lead, ALERT_CHARS), badge: a.badge || label.is_some() && !act, ..a }),
        dim,
        lines,
        hint: said.hint.map(|(kind, words)| (hint_symbol(&kind), words)),
        hours: hours(state, show["hours"].as_u64().unwrap_or(0) as usize),
    }
}

fn hint_symbol(kind: &str) -> &'static str {
    match kind {
        "snow" => "snowflake",
        "mix" => "cloud.sleet.fill",
        "storm" => "cloud.bolt.fill",
        "unchecked" => "exclamationmark.circle",
        _ => "drop.fill",
    }
}

/// Where a panel of `size` goes to stand beside `thing` (x, y, width, height) within the work area:
/// above what sits at the bottom of the screen, below what sits at the top, in line with the left
/// end of something wide and centered on something small.
pub fn beside(thing: (i32, i32, i32, i32), size: (i32, i32), area: (i32, i32, i32, i32), gap: i32) -> (i32, i32) {
    let (x, y, w, h) = thing;
    let left = if w > size.0 { x } else { x + (w - size.0) / 2 };
    let low = y + h / 2 > area.1 + area.3 / 2;
    let most = area.0 + area.2 - size.0 - gap;
    (left.min(most).max(area.0 + gap), if low { (area.1 + area.3 - size.1 - gap).max(area.1) } else { area.1 + gap })
}

/// Which of the hours to show when only `room` of `all` fit. With fewer than six, every second
/// hour reaches twice as far: 4, 6, 8 and 10 PM instead of 4 to 7 PM.
pub fn hours_in(room: usize, all: usize) -> Vec<usize> {
    if room < all && room < 6 {
        (0..all).step_by(2).take(room).collect()
    } else {
        (0..all.min(room)).collect()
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

    /// 4 PM on 1 July 2026 in a place five hours behind UTC.
    const NOW: i64 = 1_782_939_600_000;
    const HOUR: i64 = 3_600_000;

    fn iso(ms: i64) -> String {
        use chrono::TimeZone;
        chrono::Utc.timestamp_millis_opt(ms).unwrap().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
    }

    fn state() -> Value {
        json!({ "status": "ok", "stale": false, "sources": { "alerts": true }, "utcOffset": -18_000, "location": { "timeZone": "" }, "alerts": [],
            "current": { "temp": 41, "feelsLike": 38, "condition": "Partly Cloudy", "icon": "partly-cloudy", "isDay": true },
            "today": { "high": 45, "low": -3 }, "daily": [{ "date": "2026-07-01", "high": 45 }, { "date": "2026-07-02", "high": 52 }], "nextPrecip": { "kind": null } })
    }

    fn rain_in(minutes: i64) -> Value {
        json!({ "kind": "rain", "certainty": "timed", "isNow": minutes <= 0, "startsAt": iso(NOW + minutes * 60_000), "endsAt": iso(NOW + 165 * 60_000), "minutesUntil": minutes.max(0), "chance": null })
    }

    fn all() -> Value {
        json!({ "condition": true, "highLow": true, "hint": true, "hours": 0 })
    }

    #[test]
    fn the_item_reads_well() {
        let bare = json!({ "hours": 0 });
        let mut s = json!({ "current": { "temp": 72, "icon": "partly-cloudy", "isDay": false }, "alerts": [], "stale": false });
        assert_eq!(item(&s, None, &bare, NOW), Item { symbol: "cloud.moon.fill", text: "72°".into(), alert: None, dim: false, lines: vec![], hint: None, hours: vec![] });
        assert_eq!(item(&s, Some("Village of Long Names"), &bare, NOW).text, "Village of Long… 72°");
        s["alerts"] = json!([{ "event": "Severe Thunderstorm Warning", "severity": "Severe", "ends": iso(NOW + HOUR * 3 / 4) }, { "event": "Flood Watch" }]);
        let got = item(&s, None, &bare, NOW);
        assert_eq!((got.symbol, got.text.as_str()), ("cloud.moon.fill", "72°"), "the sky stays in view beside an alert");
        let a = got.alert.unwrap();
        assert_eq!((a.lead.as_str(), a.sub.as_str(), a.more, a.severe(), a.badge), ("Severe T-Storm Warning", "Until 9:45 PM", 1, true, false));
        // Beside a place's name a warning in effect keeps its words, and anything less its badge.
        assert!(!item(&s, Some("Chicago"), &bare, NOW).alert.unwrap().badge);
        s["alerts"] = json!([{ "event": "Flood Watch" }]);
        assert!(item(&s, Some("Chicago"), &bare, NOW).alert.unwrap().badge);
        // Old data is dated, and no data says so.
        s = state();
        (s["stale"], s["updatedAt"]) = (json!(true), json!(iso(NOW - 2 * HOUR)));
        assert_eq!(item(&s, None, &all(), NOW).lines, ["As of 2 PM"]);
        assert!(item(&s, None, &bare, NOW).lines.is_empty());
        assert_eq!(item(&json!({ "status": "error", "current": null }), None, &bare, NOW).text, "Weather unavailable");
        let none = item(&json!({ "status": "loading", "current": null }), None, &bare, NOW);
        assert_eq!((none.text.as_str(), none.symbol, none.dim), ("", "cloud.fill", true));
        assert_eq!(item(&Value::Null, Some("Chicago"), &bare, NOW).text, "Chicago –");
    }

    #[test]
    fn rain_says_how_hard_and_whether_it_comes_back() {
        let say = |next: Value| {
            let mut s = state();
            s["nextPrecip"] = rain_in(-5);
            for (k, v) in next.as_object().unwrap() {
                s["nextPrecip"][k.as_str()] = v.clone();
            }
            message(&s, &all())
        };
        assert_eq!(say(json!({ "intensity": "heavy" })), "Heavy rain until 6:45 PM");
        assert_eq!(say(json!({ "isNow": false, "minutesUntil": 25, "intensity": "light" })), "Light rain in 25 min");
        assert_eq!(say(json!({ "isNow": false, "minutesUntil": 75, "startsAt": iso(NOW + 75 * 60_000) })), "Rain at 5:15 PM", "counted down in the last hour only, as in the headline");
        assert_eq!(say(json!({ "resumesAt": iso(NOW + 3 * HOUR), "resumesKind": "rain" })), "Rain on and off");
        assert_eq!(say(json!({ "resumesAt": iso(NOW + 3 * HOUR), "resumesKind": "storm" })), "Storms at 7 PM");
    }

    #[test]
    fn a_warning_that_strikes_within_minutes_holds_the_turn() {
        let with = |event: &str, ends: i64| json!({ "alerts": [{ "event": "Flood Watch" }, { "event": event, "severity": "Severe", "ends": iso(ends) }] });
        assert!(urgent(&with("Tornado Warning", NOW + HOUR), NOW));
        assert!(!urgent(&with("Tornado Warning", NOW - 1), NOW), "it is over");
        assert!(!urgent(&with("Tornado Watch", NOW + HOUR), NOW));
        assert!(!urgent(&with("Flood Warning", NOW + HOUR), NOW));
    }

    #[test]
    fn an_alert_says_what_and_until_when() {
        let say = |a: Value| {
            let mut s = state();
            s["alerts"] = json!([a]);
            let a = strip(&s, &all(), NOW).alert.unwrap();
            format!("{} / {}", a.lead, a.sub)
        };
        assert_eq!(say(json!({ "event": "Tornado Warning", "ends": iso(NOW + 45 * 60_000) })), "Tornado Warning / Until 4:45 PM");
        assert_eq!(say(json!({ "event": "Winter Weather Advisory", "amount": "Snow 2–4 in", "ends": iso(NOW + 14 * HOUR) })), "Winter Weather Advisory / Snow 2–4 in · until Thu 6 AM");
        assert_eq!(say(json!({ "event": "Winter Storm Watch", "onset": iso(NOW + 26 * HOUR), "ends": iso(NOW + 50 * HOUR) })), "Winter Storm Watch / From Thu 6 PM");
        assert_eq!(say(json!({ "event": "Special Weather Statement", "topic": "Patchy dense fog", "ends": iso(NOW + HOUR) })), "Patchy dense fog / Special statement · until 5 PM");
        assert_eq!(say(json!({ "event": "Special Weather Statement", "topic": "Patchy dense fog" })), "Patchy dense fog / Special statement");
        assert_eq!(say(json!({ "event": "Wind Advisory" })), "Wind Advisory / ");
    }

    /// What stands in the one place for a message: the alert, or what comes before it.
    fn message(s: &Value, show: &Value) -> String {
        let got = strip(s, show, NOW);
        match (got.alert, got.hint) {
            (Some(a), Some((_, hint))) if a.badge => format!("! {hint}"),
            (Some(a), None) if !a.badge => a.lead,
            (None, hint) => hint.map(|h| h.1).unwrap_or_default(),
            odd => panic!("a badge goes with a message, and only then: {odd:?}"),
        }
    }

    #[test]
    fn the_message_is_the_one_that_matters_most() {
        let warning = json!({ "event": "Tornado Warning", "severity": "Extreme" });
        let later = json!({ "event": "Winter Storm Warning", "severity": "Severe", "onset": iso(NOW + 5 * HOUR) });
        let advisory = json!({ "event": "Wind Advisory", "severity": "Moderate" });
        let snow = json!({ "event": "Winter Weather Advisory", "severity": "Moderate", "amount": "Snow 2–4 in" });
        let watch = json!({ "event": "Winter Storm Watch", "severity": "Severe", "onset": iso(NOW + 50 * HOUR) });
        let likely = json!({ "kind": "rain", "certainty": "likely", "isNow": false, "startsAt": iso(NOW + 2 * HOUR), "minutesUntil": 120, "chance": 70 });
        let dry = json!({ "kind": null });
        let say = |alert: Option<&Value>, next: &Value, checked: bool| {
            let mut s = state();
            s["alerts"] = json!(alert.into_iter().collect::<Vec<_>>());
            s["nextPrecip"] = next.clone();
            s["sources"]["alerts"] = json!(checked);
            message(&s, &all())
        };
        let storm = json!({ "event": "Winter Storm Warning", "severity": "Severe", "ends": iso(NOW + 6 * HOUR) });
        let river = json!({ "event": "Flood Warning", "severity": "Severe", "ends": iso(NOW + 100 * HOUR) });
        for alert in [&warning, &storm] {
            assert_eq!(say(Some(alert), &rain_in(25), true), alert["event"].as_str().unwrap());
        }
        // One for later, or for days on end, lets the next hour speak.
        for alert in [&later, &river] {
            assert_eq!(say(Some(alert), &rain_in(25), true), "! Rain in 25 min");
            assert_eq!(say(Some(alert), &likely, true), alert["event"].as_str().unwrap());
        }
        assert_eq!(say(Some(&advisory), &rain_in(25), true), "! Rain in 25 min");
        assert_eq!(say(Some(&advisory), &rain_in(-5), true), "! Rain until 6:45 PM");
        assert_eq!(say(Some(&snow), &rain_in(25), true), "! Rain in 25 min");
        assert_eq!(say(Some(&snow), &rain_in(-5), true), "Winter Weather Advisory", "it says how much is falling");
        assert_eq!(say(Some(&advisory), &likely, true), "Wind Advisory");
        assert_eq!(say(Some(&watch), &likely, true), "! Rain likely 6 PM");
        assert_eq!(say(Some(&watch), &rain_in(165), true), "! Rain at 6:45 PM");
        assert_eq!(say(Some(&watch), &dry, true), "Winter Storm Watch");
        assert_eq!(say(None, &dry, true), "");
        // Alerts that could not be checked are not "no alerts".
        assert_eq!(say(None, &dry, false), "Alerts not checked");
        assert_eq!(say(None, &likely, false), "Alerts not checked");
        assert_eq!(say(None, &rain_in(25), false), "Rain in 25 min");
        assert_eq!(say(Some(&warning), &dry, false), "Tornado Warning");
        // With the timing switched off in Settings only alerts speak; old data makes no promises.
        let mut s = state();
        s["nextPrecip"] = rain_in(25);
        assert_eq!(message(&s, &json!({ "hint": false })), "");
        s["stale"] = json!(true);
        s["sources"]["alerts"] = json!(false);
        assert_eq!(message(&s, &all()), "");
    }

    #[test]
    fn rain_is_told_as_surely_as_it_is_known() {
        let mut s = state();
        s["nextPrecip"] = rain_in(38);
        let mut say = |key: &str, v: Value| { s["nextPrecip"][key] = v; message(&s, &all()) };
        assert_eq!(say("chance", Value::Null), "Rain in 40 min");
        assert_eq!(say("minutesUntil", json!(2)), "Rain in 5 min");
        assert_eq!(say("minutesUntil", json!(165)), "Rain at 4:38 PM");
        assert_eq!(say("certainty", json!("possible")), "Rain possible 4:38 PM");
        assert_eq!(say("certainty", json!("likely")), "Rain likely 4:38 PM");
        assert_eq!(say("minutesUntil", json!(0)), "Rain likely");
        assert_eq!(say("certainty", json!("chance")), "Chance of rain");
        assert_eq!(say("chance", json!(29)), "");
        assert_eq!(say("chance", json!(45)), "Chance of rain");
        assert_eq!(say("kind", json!("storm")), "Chance of storms");
        say("certainty", json!("timed"));
        say("isNow", json!(true));
        assert_eq!(say("kind", json!("snow")), "Snow until 6:45 PM");
        assert_eq!(say("endsAt", Value::Null), "Snow now");
    }

    #[test]
    fn the_evening_looks_ahead() {
        let mut s = state();
        let below = |s: &Value, now: i64| strip(s, &all(), now).below;
        assert_eq!(below(&s, NOW + 2 * HOUR - 1), "H 45° · L −3°");
        assert_eq!(below(&s, NOW + 2 * HOUR), "Low −3° · Tmrw 52°");
        assert_eq!(strip(&s, &all(), NOW + 2 * HOUR).below_short, "Low −3°");
        s["daily"] = json!([{ "date": "2026-07-01", "high": 45 }]);
        assert_eq!(below(&s, NOW + 2 * HOUR), "H 45° · L −3°", "tomorrow is not known");
        s["today"]["high"] = Value::Null;
        assert_eq!(below(&s, NOW), "H – · L −3°");
    }

    #[test]
    fn what_it_feels_like_is_told_when_it_matters() {
        let mut s = state();
        let mut feels = |t: i64| { s["current"]["feelsLike"] = json!(t); item(&s, None, &all(), NOW).lines[0].clone() };
        assert_eq!(feels(32), "Partly Cloudy");
        assert_eq!(feels(31), "Partly Cloudy · feels 31°");
        assert_eq!(feels(-31), "Partly Cloudy · feels −31°");
        assert_eq!(feels(51), "Partly Cloudy · feels 51°");
        s["current"]["condition"] = json!("Thunderstorms in Vicinity");
        assert_eq!(strip(&s, &all(), NOW).feels, "");
        s["current"]["condition"] = json!("Snow");
        s["stale"] = json!(true);
        assert_eq!(strip(&s, &all(), NOW).feels, "");
    }

    #[test]
    fn a_panel_stands_beside_what_was_clicked() {
        let (size, full_hd) = ((360, 600), (0, 0, 1920, 1032));
        assert_eq!(beside((12, 1032, 900, 48), size, full_hd, 8), (12, 424), "the strip");
        assert_eq!(beside((1700, 1040, 24, 32), size, full_hd, 8), (1532, 424), "the tray icon: centered, if it fits");
        assert_eq!(beside((900, 0, 300, 24), size, (0, 24, 1440, 876), 8), (870, 32), "the menu bar");
        assert_eq!(beside((-1900, 1060, 800, 40), size, (-1920, 20, 1920, 1040), 8), (-1900, 452), "a screen to the left");
        assert_eq!(beside((0, 560, 300, 40), (360, 700), (0, 0, 800, 560), 8).1, 0, "too tall: from the top");
    }

    #[test]
    fn few_hours_reach_further() {
        assert_eq!(hours_in(8, 8), [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(hours_in(6, 8), [0, 1, 2, 3, 4, 5]);
        assert_eq!(hours_in(5, 8), [0, 2, 4, 6]);
        assert_eq!(hours_in(4, 8), [0, 2, 4, 6]);
        assert_eq!(hours_in(2, 8), [0, 2]);
        assert_eq!(hours_in(4, 4), [0, 1, 2, 3]);
        assert!(hours_in(0, 8).is_empty() && hours_in(3, 0).is_empty());
    }

    #[test]
    fn upcoming_hours_go_by_the_clock_of_the_place() {
        // Chicago falls back at 2 AM on November 1, 2026 (7:00 UTC): 1 AM comes twice.
        let row = |utc: &str, temp: i64, icon: &str| json!({ "time": format!("2026-11-01T{utc}:00:00.000Z"), "temp": temp, "icon": icon, "isDay": false });
        let s = json!({ "current": { "temp": 41 }, "utcOffset": -18_000, "location": { "timeZone": "America/Chicago" },
            "hourly": [row("05", 41, "clear"), row("06", 40, "clear"), row("07", 39, "rain"), row("08", -2, "snow")] });
        let got = item(&s, None, &json!({ "hours": 8 }), NOW).hours;
        assert_eq!(got.iter().map(|h| h.label.as_str()).collect::<Vec<_>>(), ["1AM", "1AM", "2AM"]);
        assert_eq!(got[2], Hour { symbol: "cloud.snow.fill", temp: "−2°".into(), label: "2AM".into() });
        assert_eq!(item(&s, None, &json!({ "hours": 2 }), NOW).hours.len(), 2);
        assert!(item(&s, None, &json!({ "hours": 0 }), NOW).hours.is_empty());
        assert!(item(&Value::Null, None, &json!({ "hours": 8 }), NOW).hours.is_empty());
    }

    #[test]
    fn the_words_follow_the_settings() {
        let mut s = state();
        s["nextPrecip"] = rain_in(25);
        let got = item(&s, None, &all(), NOW);
        assert_eq!(got.lines, ["Partly Cloudy", "H 45° · L −3°"]);
        assert_eq!(got.hint, Some(("drop.fill", "Rain in 25 min".into())));
        assert_eq!(item(&s, Some("Chicago"), &all(), NOW).lines, ["H 45° · L −3°"]);
        let none = item(&s, None, &json!({ "hours": 0 }), NOW);
        assert!(none.lines.is_empty() && none.hint.is_none());
        s["today"] = Value::Null;
        assert_eq!(item(&s, None, &all(), NOW).lines, ["Partly Cloudy"]);
    }
}
