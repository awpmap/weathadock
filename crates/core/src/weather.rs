//! Merges National Weather Service and Open-Meteo responses into the `WeatherState` JSON
//! described in docs/UI-CONTRACT.md. Pure functions over JSON values: no network, no clock.

use chrono::{DateTime, FixedOffset, TimeZone, Timelike, Utc};
use serde_json::{json, Value};

pub const USER_AGENT: &str = "WeathaDockDesktop/1.1 (desktop weather widget)";
const WET_THRESHOLD: f64 = 0.004; // inches per 15 minutes (about 0.1 mm)
const HOUR_MS: i64 = 3_600_000;
const STEP_MS: i64 = 15 * 60_000;
const DAY_MS: i64 = 86_400_000;

/// What the NWS calls returned. `alerts` is `None` when the alerts call itself failed.
#[derive(Default, Debug, Clone)]
pub struct NwsData {
    pub time_zone: Option<String>,
    pub daily: Vec<Value>,
    pub hourly: Vec<Value>,
    pub alerts: Option<Vec<Value>>,
    /// How high the forecast's grid square lies, in metres.
    pub elevation: Option<f64>,
    /// The radar that covers the place ("KLOT").
    pub radar: Option<String>,
}

// ---------------------------------------------------------------- helpers

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}
fn round(v: &Value) -> Value {
    num(v).map(|n| json!(n.round() as i64)).unwrap_or(Value::Null)
}
fn opt(v: Option<f64>) -> Value {
    v.map(|n| json!(n)).unwrap_or(Value::Null)
}
fn iso(ms: i64) -> String {
    Utc.timestamp_millis_opt(ms).single().map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()).unwrap_or_default()
}
fn parse_ms(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp_millis())
}
/// A time nowhere near `now` is garbage from a broken response, not weather.
fn near(ms: i64, now: i64) -> bool {
    ms.checked_sub(now).map_or(false, |d| d.unsigned_abs() < 40 * DAY_MS as u64)
}
/// A time the services send as seconds since 1970, in milliseconds. Never overflows.
fn stamp_ms(v: &Value, now: i64) -> Option<i64> {
    Some((num(v)? as i64).saturating_mul(1000)).filter(|ms| near(*ms, now))
}
pub(crate) fn time_of(v: &Value, key: &str) -> Option<i64> {
    v[key].as_str().and_then(parse_ms)
}
fn at(v: &Value, key: &str, i: usize) -> Value {
    v.get(key).and_then(|a| a.get(i)).cloned().unwrap_or(Value::Null)
}
fn compass(deg: &Value) -> Value {
    const NAMES: [&str; 16] = ["N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW", "NW", "NNW"];
    num(deg).map(|d| json!(NAMES[((d / 22.5).round() as i64).rem_euclid(16) as usize])).unwrap_or(Value::Null)
}
pub(crate) fn local(ms: i64, offset: i32) -> DateTime<FixedOffset> {
    let tz = FixedOffset::east_opt(offset).unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
    tz.timestamp_millis_opt(ms).single().unwrap_or_else(|| tz.timestamp_millis_opt(0).unwrap())
}
fn local_date(ms: i64, offset: i32) -> String {
    local(ms, offset).format("%Y-%m-%d").to_string()
}
/// "4 PM", "4:15 PM"
pub(crate) fn clock(ms: i64, offset: i32) -> String {
    let d = local(ms, offset);
    let (pm, h) = d.hour12();
    let suffix = if pm { "PM" } else { "AM" };
    if d.minute() == 0 { format!("{h} {suffix}") } else { format!("{h}:{:02} {suffix}", d.minute()) }
}
fn noon_ms(date: &str) -> i64 {
    parse_ms(&format!("{date}T12:00:00Z")).unwrap_or(0)
}
fn weekday(date: &str) -> String {
    Utc.timestamp_millis_opt(noon_ms(date)).single().map(|d| d.format("%a").to_string()).unwrap_or_default()
}
fn add_days(date: &str, n: i64) -> String {
    iso(noon_ms(date) + n * DAY_MS).get(..10).unwrap_or(date).to_string()
}
fn weekday_of(ms: i64, offset: i32) -> String {
    local(ms, offset).format("%a").to_string()
}
/// "10 mph" -> 10, "5 to 10 mph" -> 10
fn wind_mph(v: &Value) -> Value {
    let nums: Vec<i64> = v.as_str().unwrap_or("").split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse().ok()).collect();
    match nums.as_slice() {
        [] => Value::Null,
        [a] => json!(a),
        [_, b, ..] => json!(b),
    }
}
fn c_to_f(v: &Value) -> Value {
    num(v).map(|c| json!((c * 9.0 / 5.0 + 32.0).round() as i64)).unwrap_or(Value::Null)
}
fn round_to(n: f64, places: i32) -> f64 {
    let m = 10f64.powi(places);
    (n * m).round() / m
}
/// Visibility the way it is shown: tenths of a mile up to ten miles, whole miles beyond.
fn miles_shown(miles: f64) -> Value {
    let m = round_to(miles, 1);
    json!(if m > 10.0 { m.round() } else { m })
}

// ---------------------------------------------------------------- weather codes

fn wmo(code: i64) -> (&'static str, &'static str) {
    match code {
        0 => ("clear", "Clear"),
        1 => ("mostly-clear", "Mostly Clear"),
        2 => ("partly-cloudy", "Partly Cloudy"),
        3 => ("cloudy", "Cloudy"),
        45 => ("fog", "Fog"),
        48 => ("fog", "Freezing Fog"),
        51 => ("drizzle", "Light Drizzle"),
        53 => ("drizzle", "Drizzle"),
        55 => ("drizzle", "Heavy Drizzle"),
        56 | 57 => ("sleet", "Freezing Drizzle"),
        61 => ("rain", "Light Rain"),
        63 => ("rain", "Rain"),
        65 => ("heavy-rain", "Heavy Rain"),
        66 | 67 => ("sleet", "Freezing Rain"),
        71 => ("snow", "Light Snow"),
        73 => ("snow", "Snow"),
        75 => ("snow", "Heavy Snow"),
        77 => ("snow", "Snow Grains"),
        80 => ("rain", "Light Showers"),
        81 => ("rain", "Showers"),
        82 => ("heavy-rain", "Heavy Showers"),
        85 => ("snow", "Snow Showers"),
        86 => ("snow", "Heavy Snow Showers"),
        95 => ("thunderstorm", "Thunderstorms"),
        96 | 99 => ("thunderstorm", "Thunderstorms with Hail"),
        _ => ("cloudy", ""),
    }
}
fn code_of(v: &Value) -> i64 {
    num(v).map(|n| n as i64).unwrap_or(-1)
}

fn precip_kind(code: i64, precip: f64, snowfall: f64) -> &'static str {
    if code >= 95 {
        "storm"
    } else if matches!(code, 56 | 57 | 66 | 67) {
        "mix"
    } else if matches!(code, 71 | 73 | 75 | 77 | 85 | 86) {
        "snow"
    } else if snowfall > 0.0 {
        if precip > 0.0 && (51..=67).contains(&code) { "mix" } else { "snow" }
    } else {
        "rain"
    }
}

/// Icon for one part of an NWS short forecast ("Chance Rain Showers", already in lower case).
fn clause_icon(t: &str) -> &'static str {
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    let word = |w: &str| t.split(|c: char| !c.is_ascii_alphabetic()).any(|part| part == w);
    if has(&["thunder", "t-storm", "tstorm"]) {
        "thunderstorm"
    } else if has(&["sleet", "wintry", "freezing rain", "freezing drizzle"]) || word("ice") || (t.contains("rain") && t.contains("snow")) {
        "sleet"
    } else if has(&["snow", "flurr", "blizzard"]) {
        "snow"
    } else if t.contains("heavy rain") {
        "heavy-rain"
    } else if t.contains("drizzle") {
        "drizzle"
    } else if has(&["rain", "shower"]) {
        "rain"
    } else if has(&["fog", "haze", "mist", "smoke", "dust"]) || word("sand") || word("ash") {
        "fog"
    } else if has(&["wind", "breezy", "blustery"]) && !has(&["cloud", "sun", "clear"]) {
        "wind"
    } else if t.contains("mostly cloudy") {
        "cloudy"
    } else if has(&["partly sunny", "partly cloudy", "increasing clouds", "decreasing clouds", "becoming", "clearing"]) {
        "partly-cloudy"
    } else if has(&["mostly sunny", "mostly clear"]) {
        "mostly-clear"
    } else if has(&["cloud", "overcast"]) {
        "cloudy"
    } else {
        "clear"
    }
}

/// How much an icon says about the weather; the more telling one stands for a whole period.
fn icon_rank(icon: &str) -> u8 {
    match icon {
        "thunderstorm" => 11,
        "sleet" => 10,
        "snow" => 9,
        "heavy-rain" => 8,
        "rain" => 7,
        "drizzle" => 6,
        "fog" => 5,
        "wind" => 4,
        "cloudy" => 3,
        "partly-cloudy" => 2,
        "mostly-clear" => 1,
        _ => 0,
    }
}

/// Icon for an NWS short forecast, so the picture always agrees with the words beside it.
/// "Mostly Sunny then Slight Chance Showers" has two parts: the most telling part wins, but
/// a slight chance of rain or snow never outranks what the rest of the period is like.
pub fn icon_from_text(text: &str) -> &'static str {
    let t = text.to_lowercase();
    let mut best: Option<(&'static str, bool)> = None;
    for clause in t.split(" then ") {
        let icon = clause_icon(clause);
        let slight = icon_rank(icon) >= 6 && (clause.contains("slight chance") || clause.contains("isolated"));
        best = Some(match best {
            Some((held, held_slight)) if held_slight == slight && icon_rank(held) >= icon_rank(icon) => (held, held_slight),
            Some((held, false)) if slight => (held, false),
            _ => (icon, slight),
        });
    }
    best.map_or("clear", |b| b.0)
}

/// What the air feels like the way the National Weather Service reports it: wind chill in
/// the cold (50°F and below, wind above 3 mph), heat index in the heat (80°F and above),
/// and otherwise simply the temperature. All in °F, mph and percent.
pub fn feels_like(temp: f64, wind: Option<f64>, humidity: Option<f64>) -> f64 {
    if temp <= 50.0 {
        if let Some(v) = wind.filter(|v| *v > 3.0) {
            let p = v.powf(0.16);
            return (35.74 + 0.6215 * temp - 35.75 * p + 0.4275 * temp * p).min(temp);
        }
    } else if temp >= 80.0 {
        if let Some(rh) = humidity.filter(|h| (0.0..=100.0).contains(h)) {
            // The NWS method: a simple estimate first, the full Rothfusz regression when that reaches 80.
            let simple = (0.5 * (temp + 61.0 + (temp - 68.0) * 1.2 + rh * 0.094) + temp) / 2.0;
            if simple < 80.0 {
                return simple;
            }
            let (t, r) = (temp, rh);
            let mut hi = -42.379 + 2.04901523 * t + 10.14333127 * r - 0.22475541 * t * r - 0.00683783 * t * t - 0.05481717 * r * r
                + 0.00122874 * t * t * r
                + 0.00085282 * t * r * r
                - 0.00000199 * t * t * r * r;
            if r < 13.0 && t <= 112.0 {
                hi -= ((13.0 - r) / 4.0) * ((17.0 - (t - 95.0).abs()) / 17.0).max(0.0).sqrt();
            } else if r > 85.0 && t <= 87.0 {
                hi += ((r - 85.0) / 10.0) * ((87.0 - t) / 5.0);
            }
            return hi;
        }
    }
    temp
}

fn feels(temp: Option<f64>, wind: Option<f64>, humidity: Option<f64>) -> Value {
    temp.map(|t| json!(feels_like(t, wind, humidity).round() as i64)).unwrap_or(Value::Null)
}

fn kind_word(kind: &str) -> &'static str {
    match kind {
        "snow" => "Snow",
        "mix" => "Wintry mix",
        "storm" => "Thunderstorms",
        _ => "Rain",
    }
}

// ---------------------------------------------------------------- requests

pub fn open_meteo_url(lat: f64, lon: f64) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}\
&current=temperature_2m,relative_humidity_2m,is_day,precipitation,weather_code,pressure_msl,wind_speed_10m,wind_direction_10m,wind_gusts_10m\
&minutely_15=precipitation,snowfall,weather_code\
&hourly=temperature_2m,relative_humidity_2m,dew_point_2m,precipitation_probability,precipitation,snowfall,weather_code,wind_speed_10m,wind_direction_10m,visibility,uv_index,is_day\
&daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,precipitation_probability_max\
&temperature_unit=fahrenheit&wind_speed_unit=mph&precipitation_unit=inch&timezone=auto&timeformat=unixtime&forecast_days=15&forecast_hours=72&forecast_minutely_15=52&past_minutely_15=0"
    )
}

/// The 51 runs of the European ensemble, two weeks ahead: how far they spread says how sure a
/// forecast that far out can be.
pub fn ensemble_url(lat: f64, lon: f64) -> String {
    format!(
        "https://ensemble-api.open-meteo.com/v1/ensemble?latitude={lat}&longitude={lon}&models=ecmwf_ifs025\
&daily=temperature_2m_max,temperature_2m_min&temperature_unit=fahrenheit&timezone=auto&timeformat=unixtime&forecast_days=15"
    )
}

/// The Weather Service's page for a radar.
pub fn radar_page(station: &str) -> Option<String> {
    (station.len() == 4 && station.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())).then(|| format!("https://radar.weather.gov/station/{station}/standard"))
}

/// Parse a zippopotam.us response into a place.
pub fn place_from_zippopotam(zip: &str, body: &Value) -> Option<Value> {
    let p = body.get("places")?.get(0)?;
    let coord = |k: &str| p.get(k)?.as_str()?.parse::<f64>().ok().map(|n| round_to(n, 4));
    Some(json!({
        "zip": zip,
        "city": p.get("place name")?.as_str()?,
        "state": p.get("state abbreviation")?.as_str()?,
        "lat": coord("latitude")?,
        "lon": coord("longitude")?,
    }))
}

/// The place from Open-Meteo's geocoder answer for a zip: the first US result that lists the
/// zip among its postcodes. The fallback when zippopotam.us does not know the zip.
pub fn place_from_geocoder(zip: &str, body: &Value) -> Option<Value> {
    let hit = body["results"].as_array()?.iter().find(|r| {
        r["country_code"] == "US" && r["postcodes"].as_array().map_or(false, |p| p.iter().any(|z| z == zip))
    })?;
    let admin = hit["admin1"].as_str().unwrap_or("");
    Some(json!({
        "zip": zip, "city": hit["name"].as_str()?, "state": state_abbreviation(admin).unwrap_or(admin),
        "lat": round_to(num(&hit["latitude"])?, 4), "lon": round_to(num(&hit["longitude"])?, 4),
    }))
}

/// "Illinois" -> "IL"
pub fn state_abbreviation(name: &str) -> Option<&'static str> {
    const STATES: [(&str, &str); 52] = [
        ("Alabama", "AL"), ("Alaska", "AK"), ("Arizona", "AZ"), ("Arkansas", "AR"), ("California", "CA"), ("Colorado", "CO"),
        ("Connecticut", "CT"), ("Delaware", "DE"), ("District of Columbia", "DC"), ("Florida", "FL"), ("Georgia", "GA"),
        ("Hawaii", "HI"), ("Idaho", "ID"), ("Illinois", "IL"), ("Indiana", "IN"), ("Iowa", "IA"), ("Kansas", "KS"),
        ("Kentucky", "KY"), ("Louisiana", "LA"), ("Maine", "ME"), ("Maryland", "MD"), ("Massachusetts", "MA"),
        ("Michigan", "MI"), ("Minnesota", "MN"), ("Mississippi", "MS"), ("Missouri", "MO"), ("Montana", "MT"),
        ("Nebraska", "NE"), ("Nevada", "NV"), ("New Hampshire", "NH"), ("New Jersey", "NJ"), ("New Mexico", "NM"),
        ("New York", "NY"), ("North Carolina", "NC"), ("North Dakota", "ND"), ("Ohio", "OH"), ("Oklahoma", "OK"),
        ("Oregon", "OR"), ("Pennsylvania", "PA"), ("Puerto Rico", "PR"), ("Rhode Island", "RI"), ("South Carolina", "SC"),
        ("South Dakota", "SD"), ("Tennessee", "TN"), ("Texas", "TX"), ("Utah", "UT"), ("Vermont", "VT"), ("Virginia", "VA"),
        ("Washington", "WA"), ("West Virginia", "WV"), ("Wisconsin", "WI"), ("Wyoming", "WY"),
    ];
    STATES.iter().find(|(n, _)| *n == name).map(|(_, a)| *a)
}

/// US zones that keep one offset all year.
const NO_DST_ZONES: [&str; 12] = [
    "America/Phoenix", "US/Arizona", "Pacific/Honolulu", "US/Hawaii", "America/Puerto_Rico", "America/St_Thomas",
    "America/Virgin", "Pacific/Guam", "Pacific/Saipan", "Pacific/Pago_Pago", "US/Samoa", "Pacific/Kwajalein",
];

/// Whether US daylight saving time is in force at `ms` for a zone whose standard offset is `std`:
/// from 2 AM standard time on the second Sunday of March to 2 AM daylight time (1 AM standard)
/// on the first Sunday of November.
fn us_dst(ms: i64, std: i32) -> bool {
    use chrono::{Datelike, NaiveDate, Weekday};
    let year = local(ms, std).year();
    let sunday = |month: u32, nth: u32| -> Option<i64> {
        let first = NaiveDate::from_ymd_opt(year, month, 1)?;
        let shift = (7 + Weekday::Sun.num_days_from_monday() as i64 - first.weekday().num_days_from_monday() as i64) % 7;
        Some(first.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis() + (shift + 7 * (nth as i64 - 1)) * DAY_MS)
    };
    let (Some(start), Some(end)) = (sunday(3, 2), sunday(11, 1)) else { return false };
    let start = start + 2 * HOUR_MS - std as i64 * 1000;
    let end = end + HOUR_MS - std as i64 * 1000;
    (start..end).contains(&ms)
}

/// The UTC offset (seconds) in force at `ms` in `time_zone`, knowing it was `offset` at `at`.
/// The state carries one offset, the one of the moment it was built; a time on the other side
/// of a daylight-saving change needs the other one. Unknown or empty zones keep `offset`.
pub fn offset_at(time_zone: &str, offset: i32, at: i64, ms: i64) -> i32 {
    if time_zone.is_empty() || !time_zone.contains('/') || NO_DST_ZONES.contains(&time_zone) {
        return offset;
    }
    let std = if us_dst(at, offset - 3600) { offset - 3600 } else { offset };
    if us_dst(ms, std) { std + 3600 } else { std }
}

// ---------------------------------------------------------------- normalisation

#[derive(Clone)]
struct Step {
    ms: i64,
    precip: f64,
    kind: Option<&'static str>,
}

const KINDS: [&str; 4] = ["rain", "snow", "mix", "storm"];
/// What the first hourly row (the one every surface labels "Now") and the current conditions share.
const NOW_KEYS: [&str; 8] = ["temp", "feelsLike", "icon", "isDay", "condition", "windSpeed", "windDir", "humidity"];
/// What only a reading can tell; left blank once the reading is too old to stand for "now".
const READING_KEYS: [&str; 5] = ["windGust", "pressure", "visibility", "uvIndex", "dewPoint"];
const SEVERITY: [&str; 4] = ["Extreme", "Severe", "Moderate", "Minor"];
const URGENCY: [&str; 4] = ["Immediate", "Expected", "Future", "Past"];
const CERTAINTY: [&str; 4] = ["Observed", "Likely", "Possible", "Unlikely"];

fn rank(value: &Value, order: &[&str]) -> usize {
    order.iter().position(|o| value.as_str() == Some(*o)).unwrap_or(order.len())
}

/// Where the wet spell that starts at `start` ends: the first of two dry steps in a row.
fn spell_end(steps: &[Step], start: usize) -> Option<usize> {
    (start + 1..steps.len()).find(|&i| steps[i].kind.is_none() && steps.get(i + 1).map_or(true, |n| n.kind.is_none()))
}

/// A lone 15-minute step with a trace of precipitation is model noise, not weather worth a
/// heads-up. It counts as dry, so the headline and the timeline bars always agree.
fn drop_traces(steps: &mut [Step]) {
    let mut i = 0;
    while i < steps.len() {
        if steps[i].kind.is_none() {
            i += 1;
            continue;
        }
        let end = spell_end(steps, i).unwrap_or(steps.len());
        if steps[i..end].iter().filter(|s| s.kind.is_some()).count() < 2 && steps[i].precip < 0.01 {
            steps[i].kind = None;
            steps[i].precip = 0.0;
        }
        i = end.max(i + 1);
    }
}

fn build_minutely(om: Option<&Value>, now: i64) -> Vec<Step> {
    let Some(m) = om.and_then(|o| o.get("minutely_15")) else { return vec![] };
    let Some(times) = m.get("time").and_then(Value::as_array) else { return vec![] };
    let mut out: Vec<Step> = Vec::new();
    for (i, t) in times.iter().enumerate() {
        // Open-Meteo's 15-minute precipitation is the "preceding 15 minutes sum": the value
        // stamped 4:00 fell from 3:45 to 4:00. A step here starts at its own time.
        let Some(ms) = stamp_ms(t, now).map(|end| end - STEP_MS) else { continue };
        if ms + STEP_MS <= now || out.last().map_or(false, |l| ms <= l.ms) {
            continue;
        }
        let precip = num(&at(m, "precipitation", i)).unwrap_or(0.0);
        let kind = (precip >= WET_THRESHOLD).then(|| {
            let code = m.get("weather_code").map(|_| code_of(&at(m, "weather_code", i))).unwrap_or(61);
            precip_kind(code, precip, num(&at(m, "snowfall", i)).unwrap_or(0.0))
        });
        out.push(Step { ms, precip: if kind.is_some() { round_to(precip, 3) } else { 0.0 }, kind });
        if out.len() >= 48 {
            break;
        }
    }
    drop_traces(&mut out);
    out
}

fn steps_json(steps: &[Step]) -> Value {
    steps.iter().map(|s| json!({ "time": iso(s.ms), "precip": s.precip, "kind": s.kind })).collect()
}

fn steps_of(state: &Value) -> Vec<Step> {
    let step = |m: &Value| {
        Some(Step { ms: time_of(m, "time")?, precip: num(&m["precip"]).unwrap_or(0.0), kind: KINDS.into_iter().find(|k| m["kind"].as_str() == Some(*k)) })
    };
    state["minutely"].as_array().into_iter().flatten().filter_map(step).collect()
}

/// A chance of precipitation below this is not worth a word: nobody plans around one in ten.
const SMALL_CHANCE: f64 = 20.0;
/// Below this the Weather Service does not expect what the 15-minute model shows.
const DOUBTFUL_CHANCE: f64 = 30.0;

/// A countdown the way it is shown. The model works in quarter hours, so a single minute would
/// claim more than anyone knows.
pub(crate) fn minutes_shown(minutes: f64) -> i64 {
    (((minutes / 5.0).round() as i64) * 5).max(5)
}

/// The highest chance of precipitation in the hours that touch `from..to`, if it is known.
fn chance_between(hourly: &[Value], from: i64, to: i64) -> Option<f64> {
    hourly.iter().filter(|h| time_of(h, "time").is_some_and(|t| t < to && t + HOUR_MS > from)).filter_map(|h| num(&h["precipProb"])).reduce(f64::max)
}

/// A pause this short is a break in the rain, not its end.
const PAUSE_MS: i64 = 90 * 60_000;
/// When the Weather Service expects rain this much sooner than the 15-minute model, the sooner one
/// is told: the cost of missing it is getting wet.
const DISAGREE_MS: i64 = 2 * HOUR_MS;
/// Rain in 15 minutes, in inches: below the first (a tenth of an inch an hour) it is light, from the
/// second on (three tenths) heavy.
const LIGHT: f64 = 0.025;
const HEAVY: f64 = 0.075;

/// What falls in a wet spell: the gravest kind in it.
fn kind_of_spell(spell: &[Step]) -> &'static str {
    let has = |k: &str| spell.iter().any(|s| s.kind == Some(k));
    if has("storm") {
        "storm"
    } else if has("mix") || (has("snow") && has("rain")) {
        "mix"
    } else if has("snow") {
        "snow"
    } else {
        "rain"
    }
}

/// "light" when a spell of rain stays so to its end, "heavy" when it pours in its first hour.
fn intensity(spell: &[Step]) -> Option<&'static str> {
    let most = |steps: &[Step]| steps.iter().map(|s| s.precip).fold(0.0, f64::max);
    if kind_of_spell(spell) != "rain" {
        None
    } else if most(&spell[..spell.len().min(4)]) >= HEAVY {
        Some("heavy")
    } else {
        (most(spell) < LIGHT).then_some("light")
    }
}

/// "Rain", "Heavy rain", "Snow": `word` names the kind.
pub(crate) fn with_intensity(intensity: Option<&str>, word: &str) -> String {
    match intensity {
        Some("light") => format!("Light {}", word.to_lowercase()),
        Some("heavy") => format!("Heavy {}", word.to_lowercase()),
        _ => word.to_string(),
    }
}

/// Whether a picture shows something falling.
fn wet_icon(icon: &Value) -> bool {
    matches!(icon.as_str(), Some("rain" | "heavy-rain" | "drizzle" | "snow" | "sleet" | "thunderstorm"))
}

/// The heads-up about rain or snow. `certainty` tells how far to trust it: "timed" comes from the
/// 15-minute model, "possible" too but the Weather Service gives it little chance; "likely" (half
/// or more) and "chance" come from the hourly chance alone, which `chance` then holds. A spell that
/// pauses for a short while says when it goes on (`resumesAt`, `resumesKind`). `current` is the
/// sky as it is shown, which the headline never contradicts.
fn build_next_precip(steps: &[Step], hourly: &[Value], now: i64, offset: i32, current: &Value) -> Value {
    let none = json!({ "kind": null, "certainty": null, "intensity": null, "isNow": false, "startsAt": null, "endsAt": null, "resumesAt": null, "resumesKind": null, "minutesUntil": null, "chance": null, "headline": "" });
    let with = |more: Value| {
        let mut out = none.clone();
        for (k, v) in more.as_object().into_iter().flatten() {
            out[k.as_str()] = v.clone();
        }
        out
    };

    let chance = |h: &Value| num(&h["precipProb"]).unwrap_or(0.0);
    let likely_before = |until: i64| hourly.iter().find(|h| chance(h) >= 50.0 && time_of(h, "time").is_some_and(|t| t + HOUR_MS > now && t.max(now) < until));
    // The model says when in a likely stretch the rain falls. It is not believed when it misses the
    // whole stretch.
    let missed = |start: i64| {
        let Some(mut end) = likely_before(start - DISAGREE_MS).and_then(|h| time_of(h, "time")) else { return false };
        while hourly.iter().any(|h| time_of(h, "time") == Some(end) && chance(h) >= 50.0) {
            end += HOUR_MS;
        }
        end <= start
    };
    let first_wet = steps.iter().position(|s| s.kind.is_some()).filter(|&i| !missed(steps[i].ms));
    if let Some(start) = first_wet {
        let end = spell_end(steps, start);
        let spell = &steps[start..end.unwrap_or(steps.len())];
        let kind = kind_of_spell(spell);
        let start_ms = steps[start].ms;
        let end_ms = end.map(|i| steps[i].ms);
        let is_now = start_ms <= now;
        let minutes = if is_now { 0 } else { ((start_ms - now) as f64 / 60_000.0).round().max(1.0) as i64 };
        let from = start_ms.max(now);
        let again = end.and_then(|e| steps[e..].iter().position(|s| s.kind.is_some()).map(|i| e + i)).filter(|&i| steps[i].ms - steps[end.unwrap()].ms <= PAUSE_MS);
        let then = again.map(|i| kind_of_spell(&steps[i..spell_end(steps, i).unwrap_or(steps.len())]));
        let doubtful = chance_between(hourly, from, end_ms.unwrap_or(i64::MAX).min(from + 2 * HOUR_MS)).is_some_and(|c| c < DOUBTFUL_CHANCE);
        let strength = intensity(spell).filter(|_| !doubtful);
        let word = with_intensity(strength, kind_word(kind));
        let headline = match (is_now, end_ms, doubtful) {
            (true, Some(e), false) => match again.zip(then) {
                Some((i, k)) if k == kind => format!("{word} until {}, then again around {}", clock(e, offset), clock(steps[i].ms, offset)),
                Some((i, k)) => format!("{word} until {}, then {} around {}", clock(e, offset), kind_word(k).to_lowercase(), clock(steps[i].ms, offset)),
                None => format!("{word} until {}", clock(e, offset)),
            },
            (true, None, false) => format!("{word} continuing for hours"),
            (true, Some(e), true) => format!("{word} possible until {}", clock(e, offset)),
            (true, None, true) => format!("{word} possible for the next hours"),
            (false, _, true) => format!("{word} possible around {}", clock(start_ms, offset)),
            (false, _, false) => match minutes_shown(minutes as f64) {
                m if m < 60 => format!("{word} starting in {m} min"),
                _ => format!("{word} around {}", clock(start_ms, offset)),
            },
        };
        return with(json!({
            "kind": kind, "certainty": if doubtful { "possible" } else { "timed" }, "intensity": strength, "isNow": is_now, "startsAt": iso(start_ms),
            "endsAt": end_ms.map(iso), "resumesAt": again.map(|i| iso(steps[i].ms)), "resumesKind": then, "minutesUntil": minutes, "headline": headline,
        }));
    }
    // Nothing in the 15-minute data, or nothing until long after the Weather Service expects it, or
    // no such data: the hourly chance of precipitation speaks, so the headline never says "dry"
    // beside an hour the forecast calls likely wet.
    let horizon = steps.last().map(|l| l.ms + STEP_MS);
    let until = horizon.unwrap_or(now + 12 * HOUR_MS);
    let ahead = || hourly.iter().filter(|h| time_of(h, "time").map_or(false, |t| t + HOUR_MS > now && t < until));
    // The first hour that is likely wet, or else the one with the highest chance worth a word.
    let likely = likely_before(until);
    let wettest = || ahead().filter(|h| chance(h) >= SMALL_CHANCE).fold(None, |best: Option<&Value>, h| if best.map_or(true, |b| chance(h) > chance(b)) { Some(h) } else { best });
    let hour = likely.or_else(wettest);
    // Something falls already, too little for the model to count.
    let trace = likely.is_none() && wet_icon(&current["icon"]) && hour.and_then(|h| time_of(h, "time")).map_or(true, |t| t <= now);
    if let (true, Some(words)) = (trace, current["condition"].as_str().filter(|w| !w.is_empty())) {
        return with(json!({ "isNow": true, "headline": if current["icon"] == "thunderstorm" { format!("{words} now") } else { format!("{words} now, only a trace") } }));
    }
    if let Some(h) = hour {
        let kind = match h["icon"].as_str().unwrap_or("") {
            "snow" => "snow",
            "sleet" => "mix",
            "thunderstorm" => "storm",
            "rain" | "heavy-rain" | "drizzle" => "rain",
            _ if num(&h["temp"]).map_or(false, |t| t <= 32.0) => "snow",
            _ => "rain",
        };
        let word = kind_word(kind);
        let ms = time_of(h, "time").unwrap_or(now);
        let prob = num(&h["precipProb"]).unwrap_or(0.0).round() as i64;
        let said = if likely.is_some() { format!("{word} likely") } else { format!("Chance of {}", word.to_lowercase()) };
        let (minutes, headline) = if ms <= now {
            (0, format!("{said} this hour ({prob}%)"))
        } else {
            (((ms - now) as f64 / 60_000.0).round() as i64, format!("{said} around {} ({prob}%)", clock(ms, offset)))
        };
        return with(json!({
            "kind": kind, "certainty": if likely.is_some() { "likely" } else { "chance" }, "startsAt": h["time"], "minutesUntil": minutes, "chance": prob, "headline": headline,
        }));
    }
    let headline = match horizon {
        Some(end) => match ((end - now) as f64 / HOUR_MS as f64).round() as i64 {
            hours if hours > 1 => format!("Dry for the next {hours} hours"),
            _ => "Dry for the next hour".to_string(),
        },
        None if hourly.is_empty() => "Precipitation timing unavailable".to_string(),
        None => "No precipitation expected in the next 12 hours".to_string(),
    };
    with(json!({ "headline": headline }))
}

/// The Weather Service says "Sunny" by the clock (6 AM to 6 PM); once the sun is down the
/// same sky is "Clear", and the picture beside the words is a moon.
fn night_words(text: &str) -> String {
    text.replace("Partly Sunny", "Partly Cloudy").replace("Sunny", "Clear")
}

fn build_hourly(nws: Option<&NwsData>, om: Option<&Value>, now: i64) -> Vec<Value> {
    let h = om.and_then(|o| o.get("hourly")).filter(|h| h.get("time").map_or(false, Value::is_array));
    let hour_start = now.div_euclid(HOUR_MS) * HOUR_MS;
    let om_index = |ms: i64| -> Option<usize> {
        let key = ms.div_euclid(HOUR_MS) * 3600;
        h?.get("time")?.as_array()?.iter().position(|t| num(t).map(|n| n as i64) == Some(key))
    };
    // Open-Meteo's hourly amounts are the "preceding hour sum": what is stamped 5 PM fell from
    // 4 to 5 PM and belongs to the row of 4 PM. Snow is given as its depth, in the unit it names.
    let amounts = |ms: i64| -> (Value, Value) {
        let Some((h, i)) = h.zip(om_index(ms + HOUR_MS)) else { return (Value::Null, Value::Null) };
        let inches = if om.is_some_and(|o| o["hourly_units"]["snowfall"] == "cm") { 1.0 / 2.54 } else { 1.0 };
        let snow = num(&at(h, "snowfall", i)).map(|n| round_to(n * inches, 2)).filter(|n| *n > 0.0);
        (opt(num(&at(h, "precipitation", i))), opt(snow))
    };
    let mut out = Vec::new();
    if let Some(n) = nws.filter(|n| !n.hourly.is_empty()) {
        // Forecast rows are the Weather Service's: temperature, words, and the picture that goes
        // with those words. Open-Meteo only adds what the Weather Service does not say.
        for p in &n.hourly {
            let Some(t) = time_of(p, "startTime").filter(|t| near(*t, now) && *t >= hour_start) else { continue };
            let from_om = h.zip(om_index(t));
            let mut is_day = p["isDaytime"].as_bool().unwrap_or(false);
            let (amount, snow) = amounts(t);
            if let Some((h, i)) = from_om {
                is_day = num(&at(h, "is_day", i)).map_or(is_day, |d| d == 1.0);
            }
            let mut words = p["shortForecast"].as_str().unwrap_or("").to_string();
            if !is_day {
                words = night_words(&words);
            }
            let mut icon = icon_from_text(&words);
            if words.is_empty() {
                (icon, words) = from_om.map_or(("cloudy", String::new()), |(h, i)| {
                    let (icon, words) = wmo(code_of(&at(h, "weather_code", i)));
                    (icon, words.to_string())
                });
            }
            let wind = wind_mph(&p["windSpeed"]);
            let humidity = num(&p["relativeHumidity"]["value"]);
            out.push(json!({
                "time": iso(t), "temp": round(&p["temperature"]), "feelsLike": feels(num(&p["temperature"]), num(&wind), humidity),
                "icon": icon, "isDay": is_day, "condition": words,
                "precipProb": opt(num(&p["probabilityOfPrecipitation"]["value"])), "precipAmount": amount, "snowAmount": snow,
                "windSpeed": wind, "windDir": p["windDirection"].as_str(),
                "humidity": opt(humidity), "dewPoint": c_to_f(&p["dewpoint"]["value"]),
            }));
            if out.len() >= 48 {
                break;
            }
        }
        return out;
    }
    if let Some(h) = h {
        for (i, t) in h["time"].as_array().into_iter().flatten().enumerate() {
            let Some(ms) = stamp_ms(t, now).filter(|ms| *ms >= hour_start) else { continue };
            let (icon, words) = wmo(code_of(&at(h, "weather_code", i)));
            let humidity = num(&at(h, "relative_humidity_2m", i));
            let (amount, snow) = amounts(ms);
            out.push(json!({
                "time": iso(ms), "temp": round(&at(h, "temperature_2m", i)),
                "feelsLike": feels(num(&at(h, "temperature_2m", i)), num(&at(h, "wind_speed_10m", i)), humidity),
                "icon": icon, "isDay": num(&at(h, "is_day", i)) == Some(1.0), "condition": words,
                "precipProb": opt(num(&at(h, "precipitation_probability", i))), "precipAmount": amount, "snowAmount": snow,
                "windSpeed": round(&at(h, "wind_speed_10m", i)), "windDir": compass(&at(h, "wind_direction_10m", i)),
                "humidity": opt(humidity), "dewPoint": round(&at(h, "dew_point_2m", i)),
            }));
            if out.len() >= 48 {
                break;
            }
        }
    }
    out
}

/// The days ahead, and the Weather Service's high for today (kept so the evening still shows it).
fn build_daily(nws: Option<&NwsData>, om: Option<&Value>, now: i64, offset: i32, previous: &Value) -> (Vec<Value>, Value) {
    let today = local_date(now, offset);
    let mut days: Vec<Value> = (0..7)
        .map(|i| {
            let date = add_days(&today, i);
            json!({
                "date": date, "name": if i == 0 { "Today".to_string() } else { weekday(&date) },
                "high": null, "low": null, "icon": null, "condition": "", "precipProb": null,
                "dayText": "", "nightText": "", "sunrise": null, "sunset": null,
            })
        })
        .collect();
    let find = |days: &[Value], date: &str| days.iter().position(|d| d["date"] == date);
    let mut nws_high = Value::Null;
    let mut night_in_progress = false;

    if let Some(n) = nws {
        for p in &n.daily {
            // NWS start times carry the local offset, so the first 10 characters are the local date.
            let start = p["startTime"].as_str().unwrap_or("");
            let (Some(day), Some(hour)) = (start.get(..10), start.get(11..13).and_then(|h| h.parse::<u32>().ok())) else { continue };
            let is_day = p["isDaytime"].as_bool().unwrap_or(false);
            // After midnight the night still in progress ("Overnight", or last evening's
            // "Tonight") is the rest of this night: its low is the one the hours ahead reach,
            // so it is today's low until morning. Any other period that starts before 6 AM
            // belongs to the evening before.
            let this_night = !is_day
                && match time_of(p, "endTime") {
                    Some(end) => end > now && local_date(end, offset) == today && local(end, offset).hour() <= 12,
                    None => day == today && hour < 6,
                };
            let date = if this_night {
                today.clone()
            } else if !is_day && hour < 6 {
                add_days(day, -1)
            } else {
                day.to_string()
            };
            let Some(i) = find(&days, &date) else { continue };
            let d = &mut days[i];
            if let Some(pop) = num(&p["probabilityOfPrecipitation"]["value"]) {
                d["precipProb"] = json!(num(&d["precipProb"]).unwrap_or(0.0).max(pop));
            }
            let words = p["shortForecast"].as_str().unwrap_or("");
            let detail = p["detailedForecast"].as_str().unwrap_or("");
            if is_day {
                d["high"] = round(&p["temperature"]);
                d["dayText"] = json!(detail);
                if !words.is_empty() {
                    d["condition"] = json!(words);
                    d["icon"] = json!(icon_from_text(words));
                }
                if i == 0 {
                    nws_high = d["high"].clone();
                }
            } else if !(i == 0 && night_in_progress) {
                d["low"] = round(&p["temperature"]);
                d["nightText"] = json!(detail);
                if !words.is_empty() {
                    // The night's own picture, so "Night" in the 7-day list is not the day's.
                    d["nightIcon"] = json!(icon_from_text(words));
                }
                if d["condition"].as_str().unwrap_or("").is_empty() && !words.is_empty() {
                    d["condition"] = json!(words);
                    d["icon"] = json!(icon_from_text(words));
                    // The day's words and picture are the night's (in the evening, once the
                    // daytime period has left the forecast): draw them as night, never a sun.
                    d["dayPart"] = json!(false);
                }
                night_in_progress |= this_night;
            }
        }
    }
    // In the evening the daytime period has left the forecast. Keep the high it gave for
    // today instead of switching to another model's figure for the calendar day.
    if !nws_high.is_number() && previous["nwsHigh"]["date"] == today.as_str() && previous["nwsHigh"]["value"].is_number() {
        nws_high = previous["nwsHigh"]["value"].clone();
        if days[0]["high"].is_null() {
            days[0]["high"] = nws_high.clone();
        }
    }
    if let Some(o) = om.and_then(|o| o.get("daily")).filter(|o| o.get("time").map_or(false, Value::is_array)) {
        let om_offset = om_offset(om) as i64 * 1000;
        for (i, t) in o["time"].as_array().into_iter().flatten().enumerate() {
            let Some(ms) = stamp_ms(t, now) else { continue };
            let Some(di) = find(&days, iso(ms + om_offset).get(..10).unwrap_or("")) else { continue };
            let d = &mut days[di];
            if d["high"].is_null() {
                d["high"] = round(&at(o, "temperature_2m_max", i));
            }
            if d["low"].is_null() {
                d["low"] = Some(&d["date"]).and_then(|date| night_low(om, date.as_str()?, om_offset)).unwrap_or_else(|| round(&at(o, "temperature_2m_min", i)));
            }
            if d["precipProb"].is_null() {
                d["precipProb"] = opt(num(&at(o, "precipitation_probability_max", i)));
            }
            // Picture and words always come from the same place: Open-Meteo's only when the
            // Weather Service said nothing about this day.
            if d["condition"].as_str().unwrap_or("").is_empty() {
                let (icon, words) = wmo(code_of(&at(o, "weather_code", i)));
                d["condition"] = json!(words);
                d["icon"] = json!(icon);
            }
            let stamp = |v: Value| stamp_ms(&v, now).filter(|ms| *ms > 0).map(|ms| json!(iso(ms))).unwrap_or(Value::Null);
            d["sunrise"] = stamp(at(o, "sunrise", i));
            d["sunset"] = stamp(at(o, "sunset", i));
        }
    }
    days.retain(|d| !d["high"].is_null() || !d["low"].is_null());
    for d in &mut days {
        let amount = day_amount(&[d["dayText"].as_str().unwrap_or(""), d["nightText"].as_str().unwrap_or("")]);
        d["amount"] = json!(amount);
    }
    for d in &mut days {
        if d["icon"].is_null() {
            d["icon"] = json!("cloudy");
        }
    }
    let kept = if nws_high.is_number() { json!({ "date": today, "value": nws_high }) } else { Value::Null };
    (days, kept)
}

/// The lowest temperature of the night that follows `date`, which is what the Weather Service means
/// by a day's low. Open-Meteo's own figure is the lowest of the calendar day, most often that
/// morning's. `None` when its hours do not reach through that night.
fn night_low(om: Option<&Value>, date: &str, offset_ms: i64) -> Option<Value> {
    let h = om?.get("hourly")?;
    let evening = parse_ms(&format!("{date}T18:00:00Z"))? - offset_ms;
    let hours = h["time"].as_array()?.iter().enumerate().filter_map(|(i, t)| Some(((num(t)? as i64).saturating_mul(1000), num(&at(h, "temperature_2m", i))?)));
    let night: Vec<f64> = hours.filter(|(ms, _)| (evening..evening + 15 * HOUR_MS).contains(ms)).map(|(_, t)| t).collect();
    (night.len() >= 9).then(|| json!(night.into_iter().fold(f64::MAX, f64::min).round() as i64))
}

/// The offset Open-Meteo's times of day are in.
fn om_offset(om: Option<&Value>) -> i32 {
    om.and_then(|o| num(&o["utc_offset_seconds"])).unwrap_or(0.0).clamp(-86_399.0, 86_399.0) as i32
}

/// The days after the seven of the forecast, as a rough guide: Open-Meteo's alone, since the Weather
/// Service looks no further than a week ahead.
fn build_outlook(om: Option<&Value>, now: i64, offset: i32) -> Vec<Value> {
    let (first, end) = (add_days(&local_date(now, offset), 7), add_days(&local_date(now, offset), 14));
    let Some(o) = om.and_then(|o| o.get("daily")) else { return Vec::new() };
    let row = |(i, t): (usize, &Value)| {
        let date = local_date(stamp_ms(t, now)?, om_offset(om));
        let (high, low) = (round(&at(o, "temperature_2m_max", i)), round(&at(o, "temperature_2m_min", i)));
        if date < first || date >= end || high.is_null() || low.is_null() {
            return None;
        }
        let chance = num(&at(o, "precipitation_probability_max", i));
        let (icon, words) = far_sky(code_of(&at(o, "weather_code", i)), chance, num(&low));
        Some(json!({ "date": date, "name": weekday(&date), "high": high, "low": low, "icon": icon, "condition": words, "precipProb": opt(chance) }))
    };
    o["time"].as_array().into_iter().flatten().enumerate().filter_map(row).collect()
}

/// The sky more than a week ahead, in words as plain as the forecast is rough. One run of one model
/// says "Heavy Snow" where all that is known is that snow is possible, and where the chance is
/// small not even that.
fn far_sky(code: i64, chance: Option<f64>, low: Option<f64>) -> (&'static str, &'static str) {
    let cold = low.map_or(true, |l| l <= 36.0);
    match (precip_kind(code, 0.0, 0.0), code >= 51) {
        (_, false) => wmo(code),
        _ if chance.is_some_and(|c| c < DOUBTFUL_CHANCE) => ("cloudy", "Cloudy"),
        ("storm", _) => ("thunderstorm", "Storms possible"),
        ("snow", _) if cold => ("snow", "Snow possible"),
        ("mix", _) if cold => ("sleet", "Wintry mix possible"),
        _ => ("rain", "Rain possible"),
    }
}

/// The spread of the ensemble's runs is worked out a few times a day at the source, and is asked
/// for no more often than this.
const SPREAD_EVERY_MS: i64 = 6 * HOUR_MS;
const SPREAD_KEPT_MS: i64 = 36 * HOUR_MS;

/// Whether it is time to ask for the ensemble again; `previous` is the state built last time.
pub fn spread_due(previous: &Value, now: i64) -> bool {
    time_of(&previous["spread"], "at").map_or(true, |at| !(0..SPREAD_EVERY_MS).contains(&(now - at)))
}

/// What the ensemble says about each day: `{ at, days: [{ date, high: [low end, middle, high end], low: [...] }] }`.
/// Eight runs in ten lie between the two ends.
pub fn read_spread(body: &Value, now: i64) -> Option<Value> {
    let daily = body["daily"].as_object()?;
    let runs = |name: &str, i: usize| {
        let mut all: Vec<f64> = daily.iter().filter(|(k, _)| k.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with("_member"))).filter_map(|(_, v)| num(v.get(i)?)).collect();
        all.sort_by(f64::total_cmp);
        let part = |p: f64| all[((all.len() - 1) as f64 * p).round() as usize].round() as i64;
        (all.len() >= 20).then(|| json!([part(0.1), part(0.5), part(0.9)]))
    };
    let days: Vec<Value> = (daily.get("time")?.as_array()?.iter().enumerate())
        .filter_map(|(i, t)| Some(json!({ "date": local_date(stamp_ms(t, now)?, om_offset(Some(body))), "high": runs("temperature_2m_max", i)?, "low": runs("temperature_2m_min", i)? })))
        .collect();
    (!days.is_empty()).then(|| json!({ "at": iso(now), "days": days }))
}

/// `state` with the ensemble's spread put into days 8 to 14: the middle of the runs as the high and
/// the low, and the range that most of them fall in.
pub fn with_spread(state: &Value, spread: &Value, now: i64) -> Value {
    let mut next = state.clone();
    if !time_of(spread, "at").is_some_and(|at| now - at < SPREAD_KEPT_MS) {
        return next;
    }
    for d in next["outlook"].as_array_mut().into_iter().flatten() {
        let Some(s) = spread["days"].as_array().into_iter().flatten().find(|s| s["date"] == d["date"]) else { continue };
        for (key, range) in [("high", "highRange"), ("low", "lowRange")] {
            d[key] = s[key][1].clone();
            d[range] = json!([s[key][0], s[key][2]]);
        }
        // The picture comes from another model, which may have had a colder day in mind.
        if matches!(d["icon"].as_str(), Some("snow" | "sleet")) && num(&d["low"]).is_some_and(|l| l > 36.0) {
            (d["icon"], d["condition"]) = (json!("rain"), json!("Rain possible"));
        }
    }
    next["spread"] = spread.clone();
    next
}

/// How long after the last successful check the alerts shown still count as checked.
const ALERTS_CHECKED_MS: i64 = 20 * 60_000;

fn alerts_checked(at: &Value, now: i64) -> bool {
    at.as_str().and_then(parse_ms).map_or(false, |t| now - t < ALERTS_CHECKED_MS)
}

fn alert_over(alert: &Value, now: i64) -> bool {
    time_of(alert, "ends").or(time_of(alert, "expires")).map_or(false, |end| end <= now)
}

fn build_alerts(features: &[Value], now: i64) -> Vec<Value> {
    let text = |p: &Value, k: &str| p[k].as_str().unwrap_or("").to_string();
    let mut out: Vec<Value> = features
        .iter()
        .map(|f| &f["properties"])
        .filter(|p| p["status"] == "Actual" && p["messageType"] != "Cancel" && !alert_over(p, now))
        .map(|p| {
            let event = if text(p, "event").is_empty() { "Weather Alert".to_string() } else { text(p, "event") };
            let or = |a: String, b: &str| if a.is_empty() { b.to_string() } else { a };
            // An update arrives under a new id and names the messages it takes the place of.
            let replaces: Vec<&str> =
                p["references"].as_array().into_iter().flatten().flat_map(|r| [r["identifier"].as_str(), r["@id"].as_str()]).flatten().take(40).collect();
            json!({
                "id": or(or(text(p, "id"), &text(p, "@id")), &format!("{event}-{}", text(p, "sent"))),
                "event": event,
                "severity": if rank(&p["severity"], &SEVERITY) < SEVERITY.len() { text(p, "severity") } else { "Unknown".to_string() },
                "urgency": or(text(p, "urgency"), "Unknown"),
                "certainty": or(text(p, "certainty"), "Unknown"),
                "headline": or(text(p, "headline"), &event),
                "topic": alert_topic(&event, p["parameters"]["NWSheadline"][0].as_str().unwrap_or(""), &text(p, "description")),
                "amount": alert_amount(&text(p, "description")),
                "description": text(p, "description"),
                "parts": alert_parts(&text(p, "description")),
                "instruction": text(p, "instruction"),
                "onset": p["onset"].as_str().or(p["effective"].as_str()),
                "ends": p["ends"].as_str(),
                "expires": p["expires"].as_str(),
                "sender": or(text(p, "senderName"), "National Weather Service"),
                "areaDesc": text(p, "areaDesc"),
                "replaces": replaces,
            })
        })
        .collect();
    sort_alerts(&mut out, now);
    out
}

/// How much an alert asks of the person right now, 0 the most. A warning means "act", a watch
/// "be ready", and a watch is often rated more severe than the warning beside it (a Tornado Watch
/// is Extreme, a Severe Thunderstorm Warning only Severe), so the rating alone would put the lesser
/// one first.
///
/// 0: a warning in effect. 1: a tornado or severe thunderstorm watch in effect, which has hours
/// and not days to run. 2: a warning for later. 3: an advisory or statement in effect.
/// 4: everything else, such as a watch for a storm days away.
pub(crate) fn alert_step(alert: &Value, now: i64) -> u8 {
    let event = alert["event"].as_str().unwrap_or("").to_lowercase();
    let started = time_of(alert, "onset").map_or(true, |t| t <= now + 10 * 60_000);
    match (is_warning(alert), started) {
        (true, true) => 0,
        (true, false) => 2,
        (false, true) if event == "tornado watch" || event == "severe thunderstorm watch" => 1,
        (false, true) if !event.contains("watch") && !event.contains("outlook") && rank(&alert["severity"], &SEVERITY) <= 2 => 3,
        _ => 4,
    }
}

/// Whether an alert means "act", and not "be ready" or "be careful".
fn is_warning(alert: &Value) -> bool {
    let event = alert["event"].as_str().unwrap_or("").to_lowercase();
    event.contains("warning") || event.contains("emergency") || (rank(&alert["severity"], &SEVERITY) <= 1 && alert["urgency"] == "Immediate")
}

/// What asks for action first; among equals the most severe, then the most urgent.
fn sort_alerts(alerts: &mut [Value], now: i64) {
    alerts.sort_by_key(|a| (alert_step(a, now), rank(&a["severity"], &SEVERITY), rank(&a["urgency"], &URGENCY), rank(&a["certainty"], &CERTAINTY)));
}

/// Events whose name does not say what the weather is ("Special Weather Statement").
fn vague_event(event: &str) -> bool {
    let e = event.to_lowercase();
    e.contains("statement") || e.contains("outlook") || e == "short term forecast" || e == "weather alert"
}

/// Longest topic shown, in characters.
const TOPIC_MAX: usize = 32;

/// Hazards a statement can be about, most specific first. Each is matched at the start of a word.
const TOPIC_WORDS: [(&str, &str); 34] = [
    ("funnel cloud", "Funnel clouds"),
    ("snow squall", "Snow squalls"),
    ("strong thunderstorm", "Strong thunderstorms"),
    ("strong storm", "Strong storms"),
    ("thunderstorm", "Thunderstorms"),
    ("dense fog", "Dense fog"),
    ("freezing fog", "Freezing fog"),
    ("freezing drizzle", "Freezing drizzle"),
    ("freezing rain", "Freezing rain"),
    ("black ice", "Black ice"),
    ("icy", "Icy roads"),
    ("slick", "Slick roads"),
    ("heavy snow", "Heavy snow"),
    ("lake effect", "Lake-effect snow"),
    ("lake-effect", "Lake-effect snow"),
    ("blowing snow", "Blowing snow"),
    ("snow", "Snow"),
    ("sleet", "Sleet"),
    ("hail", "Hail"),
    ("wind chill", "Wind chills"),
    ("gust", "Gusty winds"),
    ("strong wind", "Strong winds"),
    ("fire", "Fire danger"),
    ("smoke", "Smoke"),
    ("dust", "Blowing dust"),
    ("heat", "Heat"),
    ("frost", "Frost"),
    ("freez", "Freezing temperatures"),
    ("cold", "Cold"),
    ("flood", "Flooding"),
    ("rip current", "Rip currents"),
    ("fog", "Fog"),
    ("rain", "Rain"),
    ("wind", "Wind"),
];

/// Words where a headline stops naming the weather and starts naming the place, the time or
/// what it will do ("Patchy dense fog | this morning", "A strong thunderstorm | will impact ...").
const TOPIC_STOPS: [&str; 31] = [
    "for", "across", "over", "in", "until", "through", "thru", "this", "tonight", "today", "tomorrow", "from", "near", "along",
    "affecting", "impacting", "will", "is", "are", "was", "has", "have", "at", "by", "on", "into", "during", "overnight",
    "between", "expected", "remains",
];

/// What a vague alert is about, in a few words ("Patchy dense fog"), or "" when the event's
/// own name already says it or nothing usable is found. Taken from the service's short
/// headline, the "...headline..." that opens the text, its "* WHAT..." line, or else the first
/// hazard the text names.
pub fn alert_topic(event: &str, nws_headline: &str, description: &str) -> String {
    if !vague_event(event) {
        return String::new();
    }
    let opening = description.trim_start().strip_prefix("...").and_then(|r| r.split("...").next()).unwrap_or("");
    let what = description.split("* WHAT...").nth(1).map_or("", |r| r.split("\n\n").next().unwrap_or(""));
    let event_lc = event.to_lowercase();
    let first_para = description.split("\n\n").find(|p| !p.trim().is_empty()).unwrap_or("");
    [nws_headline, opening, what]
        .into_iter()
        .map(|h| topic_from_headline(h, &event_lc))
        .find(|t| !t.is_empty())
        .or_else(|| hazard_in(first_para))
        .or_else(|| hazard_in(description))
        .map(|t| {
            let mut c = t.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        })
        .unwrap_or_default()
}

fn topic_from_headline(headline: &str, event_lc: &str) -> String {
    let h = headline.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let h = h.trim_matches(|c: char| c == '.' || c == ',' || c == ' ' || c == '*');
    if h.is_empty() || h.contains("in effect") || h.contains("issued") || h.contains(event_lc) {
        return String::new();
    }
    let mut words: Vec<&str> = Vec::new();
    for w in h.split(' ') {
        if !words.is_empty() && TOPIC_STOPS.contains(&w.trim_matches(|c: char| !c.is_alphanumeric())) {
            break;
        }
        words.push(w);
    }
    if matches!(words.first(), Some(&"a") | Some(&"an") | Some(&"the")) {
        words.remove(0);
    }
    let t = words.join(" ");
    let t = t.trim_end_matches(|c: char| !c.is_alphanumeric());
    // A headline that names no weather ("Significant weather advisory") is not a topic.
    let Some(hazard) = hazard_in(t) else { return String::new() };
    // Too long to show whole: name the hazard rather than cut the sentence short.
    if t.chars().count() > TOPIC_MAX {
        hazard
    } else {
        t.to_string()
    }
}

/// The hazard named first in `text`; where two start at the same word, the more specific.
fn hazard_in(text: &str) -> Option<String> {
    let t = text.to_lowercase();
    let at_word =
        |needle: &str| t.match_indices(needle).map(|(i, _)| i).find(|&i| t[..i].chars().next_back().map_or(true, |c| !c.is_alphabetic()));
    TOPIC_WORDS
        .iter()
        .enumerate()
        .filter_map(|(order, (needle, name))| at_word(needle).map(|pos| (pos, order, *name)))
        .min()
        .map(|(_, _, name)| name.to_string())
}

/// How much snow, ice or rain an alert says will fall ("Snow 4–8 in", "Snow 2–4 in · Ice ¼ in"),
/// or "" when its text states no amount. Only the forecasters' own figures are used: an amount
/// that has already fallen, or a rate per hour, is not a forecast total.
pub fn alert_amount(description: &str) -> String {
    let text = description.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase().replace("...", ". ");
    let mut found: Vec<(&str, String)> = Vec::new();
    for sentence in text.split(|c| c == ';' || c == '*').flat_map(|s| s.split(". ")) {
        if ["fallen", "fell", "so far", "observed", "reported", "already", "since"].iter().any(|w| sentence.contains(w)) {
            continue;
        }
        let words: Vec<&str> = sentence
            .split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')')
            .map(|w| w.trim_end_matches(|c: char| c == '.' || c == ':'))
            .filter(|w| !w.is_empty())
            .collect();
        for (kind, amount) in amounts_in(&words) {
            if found.len() < 2 && !found.iter().any(|(k, _)| *k == kind) {
                found.push((kind, amount));
            }
        }
    }
    found.iter().enumerate().map(|(i, (k, a))| if i == 0 { format!("{k} {a}") } else { format!("{} {a}", k.to_lowercase()) }).collect::<Vec<_>>().join(" · ")
}

/// An alert's text in parts that can be read at a glance: `[{ title, lines }]`. The Weather Service
/// writes "* WHAT...Snow expected." and breaks its lines at 69 characters; here "What" becomes a
/// title and the lines run on.
fn alert_parts(description: &str) -> Vec<Value> {
    let mut parts: Vec<(String, Vec<String>)> = Vec::new();
    let mut fresh = true; // the next words start a line of their own
    let mut list = false; // "PRIMARY THREATS INCLUDE..." is followed by one thing a line
    for raw in description.lines() {
        let raw = raw.trim();
        if raw.is_empty() {
            fresh = true;
            continue;
        }
        let (bullet, text) = match raw.strip_prefix("* ").or(raw.strip_prefix("- ")) {
            Some(rest) => (true, rest.trim_start()),
            None => (false, raw),
        };
        let starts = fresh || bullet || list;
        let titled = text.split_once("...").filter(|(t, _)| {
            (2..=40).contains(&t.len()) && t.bytes().any(|b| b.is_ascii_uppercase()) && t.bytes().all(|b| b.is_ascii_uppercase() || matches!(b, b' ' | b'/' | b'&'))
        });
        let (text, starts) = match titled {
            Some((title, rest)) => {
                parts.push((title[..1].to_string() + &title[1..].to_lowercase(), Vec::new()));
                list = title.ends_with("INCLUDE");
                (rest, true)
            }
            None => (text, starts),
        };
        let text = text.trim_matches('.').trim_start().to_string() + if text.ends_with('.') && !text.ends_with("...") { "." } else { "" };
        if text.trim_matches('.').is_empty() {
            continue;
        }
        if parts.is_empty() {
            parts.push((String::new(), Vec::new()));
        }
        let lines = &mut parts.last_mut().unwrap().1;
        match lines.last_mut().filter(|_| !starts) {
            Some(line) => {
                line.push(' ');
                line.push_str(&text);
            }
            None => lines.push(text),
        }
        fresh = false;
    }
    parts.iter().filter(|(_, lines)| !lines.is_empty()).map(|(title, lines)| json!({ "title": title, "lines": lines })).collect()
}

/// A figure in inches, with the fractions forecasters use.
fn inches(v: f64) -> String {
    match v {
        x if x == 0.25 => "¼".to_string(),
        x if x == 0.5 => "½".to_string(),
        x if x == 0.75 => "¾".to_string(),
        x => format!("{}", (x * 100.0).round() / 100.0),
    }
}

/// What the forecasters expect to fall on a day, its daytime and its night together ("Snow 3–6 in"),
/// or "" when their texts give no amount worth a word: under half an inch of snow, or a quarter
/// inch of rain.
fn day_amount(texts: &[&str]) -> String {
    let mut out = Vec::new();
    for (kind, least) in [("Snow", 0.5), ("Ice", 0.0), ("Rain", 0.25)] {
        let (mut lo, mut hi, mut glaze) = (0.0, 0.0, false);
        for text in texts {
            for part in alert_amount(text).split(" · ") {
                let Some((_, amount)) = part.split_once(' ').filter(|(k, _)| k.eq_ignore_ascii_case(kind)) else { continue };
                glaze |= amount == "glaze";
                if let Some((a, b)) = span_of(amount) {
                    (lo, hi) = (lo + a, hi + b);
                }
            }
        }
        if hi > 0.0 && hi >= least {
            out.push(if lo == 0.0 { format!("{kind} up to {} in", inches(hi)) } else if lo == hi { format!("{kind} {} in", inches(hi)) } else { format!("{kind} {}–{} in", inches(lo), inches(hi)) });
        } else if glaze {
            out.push(format!("{kind} glaze"));
        }
    }
    out.truncate(2);
    out.join(" · ")
}

/// The two ends, in inches, of an amount as `quantity` writes it.
fn span_of(amount: &str) -> Option<(f64, f64)> {
    let (bound, rest) = match amount.strip_prefix("up to ").or(amount.strip_prefix("under ")) {
        Some(rest) => (true, rest),
        None => (false, amount),
    };
    let (figures, unit) = rest.rsplit_once(' ')?;
    let per = if unit == "ft" { 12.0 } else { 1.0 };
    let value = |s: &str| match s { "¼" => Some(0.25), "½" => Some(0.5), "¾" => Some(0.75), s => s.parse::<f64>().ok() }.map(|v| v * per);
    let (lo, hi) = figures.split_once('–').unwrap_or((figures, figures));
    Some((if bound { 0.0 } else { value(lo)? }, value(hi)?))
}

/// The kind of precipitation a word names, where the words before it can change it
/// ("freezing rain" is ice).
fn precip_word(words: &[&str], i: usize) -> Option<&'static str> {
    match words[i] {
        "snow" | "snowfall" | "sleet" => Some("Snow"),
        "ice" | "icing" => Some("Ice"),
        "rain" | "rainfall" if i > 0 && words[i - 1] == "freezing" => Some("Ice"),
        "rain" | "rainfall" => Some("Rain"),
        _ => None,
    }
}

fn amounts_in(words: &[&str]) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for i in 0..words.len() {
        // "Snow accumulations of 4 to 8 inches", "Rainfall totals between 2 and 4 inches",
        // "Additional snowfall of 1 to 2 inches", "Ice accumulations of a light glaze".
        if let Some(kind) = precip_word(words, i) {
            let mut j = i + 1;
            while j < words.len() && matches!(words[j], "and" | "sleet" | "snow" | "storm" | "total" | "new") {
                j += 1;
            }
            if j < words.len() && matches!(words[j], "accumulation" | "accumulations" | "amount" | "amounts" | "total" | "totals") {
                j += 1;
            } else if !matches!(words[i], "snowfall" | "rainfall") {
                continue;
            }
            if is_rate(&words[j..]) {
                continue; // how fast it falls, not how much
            }
            if let Some(a) = quantity(&words[j..]) {
                out.push((kind, span_across(a, &words[j..])));
            }
            continue;
        }
        // "Up to an inch of snow is possible", "1 to 2 inches of rain".
        if i > 0 && matches!(words[i], "inch" | "inches" | "foot" | "feet") && words.get(i + 1) == Some(&"of") {
            let mut k = i + 2;
            while k < words.len() && matches!(words[k], "additional" | "new" | "heavy" | "wet" | "freezing") {
                k += 1;
            }
            let Some(kind) = (k < words.len()).then(|| precip_word(words, k)).flatten() else { continue };
            if matches!(words.get(k + 1), Some(&"per") | Some(&"an") | Some(&"in")) {
                continue;
            }
            let start = (0..i).rev().take(7).last().unwrap_or(0);
            if let Some(a) = (start..i).find_map(|s| quantity(&words[s..=i])) {
                out.push((kind, a));
            }
        }
    }
    out
}

/// Whether the first figure in `words` is a rate: "1 to 2 inches per hour", "2 inches in an hour".
fn is_rate(words: &[&str]) -> bool {
    let Some(i) = words.iter().take(9).position(|w| matches!(*w, "inch" | "inches")) else { return false };
    matches!(words.get(i + 1..).unwrap_or(&[]), ["per", "hour", ..] | ["an" | "each" | "every", "hour", ..] | ["in" | "within", "an" | "one" | "1", "hour", ..])
}

/// `amount` widened when the same sentence goes on with another span for higher or other ground:
/// "1 to 3 inches in the valleys and 8 to 14 inches above 6000 feet" is 1 to 14 inches. What may
/// fall here and there ("locally up to 12 inches") stays out of it.
fn span_across(amount: String, words: &[&str]) -> String {
    let inch = |w: &&str| matches!(*w, "inch" | "inches");
    let Some(first) = words.iter().position(|w| inch(w)) else { return amount };
    let rest = &words[first + 1..];
    let Some(unit) = rest.iter().position(|w| inch(w)).filter(|&i| i >= 3 && rest[i - 2] == "to") else { return amount };
    let about = &rest[..unit - 3];
    let other = about.iter().any(|w| matches!(*w, "local" | "locally" | "localized" | "isolated" | "possible" | "up" | "per" | "gusts") || precip_word(&[w], 0).is_some());
    let more = quantity(&rest[unit - 3..]).filter(|_| !other && !is_rate(&rest[unit - 3..]));
    match (span_of(&amount), more.as_deref().and_then(span_of)) {
        (Some((a, b)), Some((c, d))) => format!("{}–{} in", inches(a.min(c)), inches(b.max(d))),
        _ => amount,
    }
}

fn number_word(w: &str) -> Option<f64> {
    let n = match w {
        "a" | "an" | "one" => 1.0,
        "two" => 2.0,
        "three" => 3.0,
        "four" => 4.0,
        "five" => 5.0,
        "six" => 6.0,
        "seven" => 7.0,
        "eight" => 8.0,
        "nine" => 9.0,
        "ten" => 10.0,
        "eleven" => 11.0,
        "twelve" => 12.0,
        "half" => 0.5,
        "quarter" => 0.25,
        "tenth" => 0.1,
        "trace" => 0.0,
        _ => return w.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0 && *n < 1000.0),
    };
    Some(n)
}

/// A figure and its unit in inches: "4", "a half", "one tenth", "a quarter of an inch".
fn figure(w: &[&str]) -> Option<(f64, usize)> {
    if matches!(w, ["a", "trace", ..]) {
        return Some((0.0, 2));
    }
    let first = number_word(w.first()?)?;
    // "three quarters", "two tenths"
    if let Some(part) = w.get(1).and_then(|x| match *x { "quarters" => Some(0.25), "tenths" => Some(0.1), _ => None }) {
        return Some((first * part, 2));
    }
    // "a half", "one quarter", "a tenth"
    if let Some(part) = w.get(1).filter(|x| matches!(**x, "half" | "quarter" | "tenth")) {
        if matches!(w[0], "a" | "an" | "one") {
            return Some((number_word(part)?, 2));
        }
    }
    Some((first, 1))
}

/// Inches per unit word, and how many words the unit took ("of an inch" is three).
fn unit(w: &[&str]) -> Option<(f64, usize)> {
    let skip = if w.first() == Some(&"of") && matches!(w.get(1), Some(&"an") | Some(&"a")) { 2 } else { 0 };
    match *w.get(skip)? {
        "inch" | "inches" => Some((1.0, skip + 1)),
        "foot" | "feet" => Some((12.0, skip + 1)),
        _ => None,
    }
}

/// "of 4 to 8 inches" -> "4–8 in"; "up to one inch" -> "up to 1 in"; "of a light glaze" -> "glaze".
fn quantity(w: &[&str]) -> Option<String> {
    let mut i = 0;
    let mut bound = "";
    while i < w.len() {
        match w[i] {
            "of" | "generally" | "around" | "near" | "about" | "approximately" | "roughly" | "mainly" | "mostly" | "between" | "from" | "range" | "ranging" => i += 1,
            "up" if w.get(i + 1) == Some(&"to") => {
                bound = "up to ";
                i += 2;
            }
            "less" | "under" if bound.is_empty() => {
                bound = "under ";
                i += if w.get(i + 1) == Some(&"than") { 2 } else { 1 };
            }
            _ => break,
        }
    }
    let w = &w[i..];
    if bound.is_empty() && matches!(w, ["a", "light", "glaze", ..] | ["a", "glaze", ..] | ["light", "glaze", ..] | ["a", "light", "coating", ..]) {
        return Some("glaze".to_string());
    }
    // "2-4" as one word
    let split: Vec<String>;
    let w: Vec<&str> = if let Some((a, b)) = w.first().and_then(|x| x.split_once('-')).filter(|(a, b)| a.parse::<f64>().is_ok() && b.parse::<f64>().is_ok()) {
        split = vec![a.to_string(), "to".to_string(), b.to_string()];
        split.iter().map(String::as_str).chain(w[1..].iter().copied()).collect()
    } else {
        w.to_vec()
    };
    let (lo, n) = figure(&w)?;
    let mut j = n;
    let lo_unit = unit(&w[j..]);
    if let Some((_, u)) = lo_unit {
        j += u;
    }
    let mut hi = None;
    if matches!(w.get(j), Some(&"to") | Some(&"and")) {
        if let Some((h, n)) = figure(&w[j + 1..]) {
            hi = Some(h);
            j += 1 + n;
        }
    }
    let (per, _) = unit(&w[j..]).or(lo_unit.filter(|_| hi.is_none()))?;
    // A figure that came with its own unit ("8 inches to a foot") keeps it.
    let lo = lo * lo_unit.map_or(per, |(u, _)| u);
    let hi = hi.map(|h| h * per);
    let (lo, hi) = match hi {
        Some(h) if h <= lo => (h, None),
        h => (lo, h),
    };
    let feet = lo >= 12.0 && lo % 12.0 == 0.0 && hi.map_or(true, |h| h % 12.0 == 0.0);
    let show = |v: f64| inches(if feet { v / 12.0 } else { v });
    let u = if feet { "ft" } else { "in" };
    Some(match hi {
        _ if lo == 0.0 && hi.is_none() => return None,
        Some(h) if lo == 0.0 => format!("up to {} {u}", show(h)),
        Some(h) => format!("{}{}–{} {u}", bound, show(lo), show(h)),
        None => format!("{}{} {u}", bound, show(lo)),
    })
}

// ---------------------------------------------------------------- station readings

/// How far from a place an official station may stand and still speak for it (kilometres),
/// how much higher or lower (metres: about 2°F of difference in the air), and how old its
/// report may be. Most stations report once an hour, so one report stays in use until the
/// next has had half an hour to arrive.
const STATION_KM: f64 = 25.0;
const STATION_RISE_M: f64 = 150.0;
const REPORT_MS: i64 = 90 * 60_000;
/// A report older than this is late: the next station is asked whether it has a newer one.
const LATE_MS: i64 = 60 * 60_000;

/// An official observing station near a place.
#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    pub id: String,
    pub name: String,
    /// How far from the place it stands, in kilometres.
    pub km: f64,
    /// How high it stands, in metres, where the service says.
    pub elevation: Option<f64>,
}

impl Station {
    /// Whether the station stands about as high as the place does. Air cools with height, so
    /// a station up the mountain does not speak for the valley, however near it is.
    pub fn level_with(&self, ground: Option<f64>) -> bool {
        match (self.elevation, ground) {
            (Some(station), Some(ground)) => (station - ground).abs() <= STATION_RISE_M,
            _ => true,
        }
    }
}

/// The wind a station measured: speed and gust in mph, the direction it blows from in degrees.
#[derive(Debug, Clone, PartialEq)]
pub struct Wind {
    pub speed: f64,
    pub from: Option<f64>,
    pub gust: Option<f64>,
}

/// A station's report in the units the app shows: °F, mph, inches of mercury and miles.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub station: Station,
    /// When the station took it, in milliseconds.
    pub at: i64,
    pub temp: f64,
    pub dew: Option<f64>,
    pub wind: Option<Wind>,
    pub pressure: Option<f64>,
    pub visibility: Option<f64>,
}

impl Reading {
    /// Whether the report is recent enough to stop looking. One that is not still stands for
    /// "now" when no other station in reach has a newer one.
    pub fn recent(&self, now: i64) -> bool {
        now.saturating_sub(self.at) <= LATE_MS
    }

    /// The newer of two late reports; of two taken together, the one of the nearer station,
    /// which is asked first.
    pub fn newer(held: Option<Reading>, next: Reading) -> Reading {
        match held {
            Some(held) if held.at >= next.at => held,
            _ => next,
        }
    }
}

/// How high a place lies, in metres: Open-Meteo says it for the exact spot, the Weather
/// Service for the grid square of its forecast.
pub fn ground_elevation(nws: Option<&NwsData>, om: Option<&Value>) -> Option<f64> {
    om.and_then(|o| num(&o["elevation"])).or_else(|| nws.and_then(|n| n.elevation))
}

/// Airports and the other official sites report under a four-character identifier ("KMDW").
/// The volunteer, roadside and school stations the service also lists do not, and they are
/// left out: nobody vouches for where their thermometers hang.
fn official(id: &str) -> bool {
    id.len() == 4 && id.starts_with(|c: char| c.is_ascii_uppercase()) && id.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

fn km_between(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat_a, lat_b) = (a.0.to_radians(), b.0.to_radians());
    let half = |d: f64| (d.to_radians() / 2.0).sin().powi(2);
    let h = half(b.0 - a.0) + lat_a.cos() * lat_b.cos() * half(b.1 - a.1);
    2.0 * 6371.0 * h.sqrt().min(1.0).asin()
}

/// The official stations within reach of a place, nearest first, out of the Weather Service's
/// list of the stations around it.
pub fn nearby_stations(list: &Value, lat: f64, lon: f64) -> Vec<Station> {
    let mut out: Vec<Station> = Vec::new();
    for f in list["features"].as_array().into_iter().flatten() {
        let p = &f["properties"];
        let Some(id) = p["stationIdentifier"].as_str().filter(|id| official(id)) else { continue };
        let spot = &f["geometry"]["coordinates"];
        let (Some(station_lon), Some(station_lat)) = (num(&spot[0]), num(&spot[1])) else { continue };
        let km = km_between((lat, lon), (station_lat, station_lon));
        if km.is_nan() || km > STATION_KM || out.iter().any(|s| s.id == id) {
            continue;
        }
        let name = p["name"].as_str().map(|n| station_name(&n.split_whitespace().collect::<Vec<_>>().join(" "))).filter(|n| !n.is_empty());
        let elevation = num(&p["elevation"]["value"]).filter(|_| unit_of(&p["elevation"]) == Some("m"));
        out.push(Station { id: id.to_string(), name: name.unwrap_or_else(|| id.to_string()), km, elevation });
    }
    out.sort_by(|a, b| a.km.total_cmp(&b.km));
    out
}

/// The Weather Service names many stations "City, City Something Airport": the city once is
/// enough ("Chicago Midway Airport").
fn station_name(name: &str) -> String {
    match name.split_once(", ") {
        Some((city, rest)) if !city.is_empty() && rest.len() > city.len() && rest.to_lowercase().starts_with(&city.to_lowercase()) => rest.to_string(),
        _ => name.to_string(),
    }
}

/// "wmoUnit:degC" -> "degC"
fn unit_of(v: &Value) -> Option<&str> {
    v["unitCode"].as_str()?.rsplit(':').next()
}

/// One value of a station report, converted by `to`. `None` when it is missing, when the
/// service's own quality control turned it down (X), questioned it (Q) or a person marked it
/// bad (B), or when it comes in a unit this code does not know: better no value than a wrong one.
fn measured(v: &Value, to: fn(&str, f64) -> Option<f64>) -> Option<f64> {
    if matches!(v["qualityControl"].as_str(), Some("X" | "Q" | "B")) {
        return None;
    }
    to(unit_of(v)?, num(&v["value"])?)
}
fn to_fahrenheit(unit: &str, v: f64) -> Option<f64> {
    let f = match unit {
        "degC" => v * 9.0 / 5.0 + 32.0,
        "degF" => v,
        _ => return None,
    };
    (-100.0..=140.0).contains(&f).then_some(f)
}
fn to_mph(unit: &str, v: f64) -> Option<f64> {
    let mph = match unit {
        "km_h-1" => v / 1.609344,
        "m_s-1" => v * 2.236936,
        _ => return None,
    };
    (0.0..=250.0).contains(&mph).then_some(mph)
}
fn to_inches_of_mercury(unit: &str, v: f64) -> Option<f64> {
    (unit == "Pa").then_some(v * 0.0002953).filter(|p| (25.0..=32.5).contains(p))
}
fn to_miles(unit: &str, v: f64) -> Option<f64> {
    (unit == "m").then_some(v / 1609.344).filter(|miles| *miles >= 0.0)
}
fn to_degrees(unit: &str, v: f64) -> Option<f64> {
    (unit == "degree_(angle)").then_some(v).filter(|d| (0.0..=360.0).contains(d))
}

/// Relative humidity in percent from the temperature and the dew point, both in °F.
fn relative_humidity(temp: f64, dew: f64) -> f64 {
    let vapour = |f: f64| {
        let c = (f - 32.0) / 1.8;
        (17.625 * c / (243.04 + c)).exp()
    };
    (100.0 * vapour(dew) / vapour(temp)).clamp(0.0, 100.0)
}

/// Read a station's latest report. `Err` says in a few words why it cannot stand for "now":
/// it is too old, or it carries no temperature.
pub fn read_station(report: &Value, station: &Station, now: i64) -> Result<Reading, String> {
    let p = &report["properties"];
    let at = time_of(p, "timestamp").ok_or("its report carries no time")?;
    let age = now.saturating_sub(at);
    if age > REPORT_MS {
        return Err(if age < 100 * DAY_MS { format!("its report is {} minutes old", age / 60_000) } else { "its report is very old".into() });
    }
    if age < -10 * 60_000 {
        return Err("its report is dated in the future".into());
    }
    let temp = measured(&p["temperature"], to_fahrenheit).ok_or("its report has no temperature")?;
    Ok(Reading {
        station: station.clone(),
        at: at.min(now),
        temp,
        // Dew never forms above the air temperature; a tenth of a degree over is rounding.
        dew: measured(&p["dewpoint"], to_fahrenheit).map(|d| d.min(temp)),
        wind: measured(&p["windSpeed"], to_mph).map(|speed| Wind {
            speed,
            from: measured(&p["windDirection"], to_degrees),
            gust: measured(&p["windGust"], to_mph),
        }),
        pressure: measured(&p["barometricPressure"], to_inches_of_mercury),
        visibility: measured(&p["visibility"], to_miles),
    })
}

/// Put what a station measured in place of what the model worked out: the air (temperature
/// and dew point, and the humidity that follows from those two), the wind as one set, the
/// pressure and the visibility. Whatever the station left out stays, kept in step with what it
/// did report. The sky words, the picture and the UV index stay as they are: the words must
/// agree with the source that times the rain, and a station does not.
fn measure(current: &mut Value, r: &Reading) {
    let whole = |n: f64| json!(n.round() as i64);
    current["temp"] = whole(r.temp);
    if let Some(dew) = r.dew.or(num(&current["dewPoint"])).map(|d| d.min(r.temp)) {
        current["dewPoint"] = whole(dew);
        current["humidity"] = whole(relative_humidity(r.temp, dew));
    }
    let mut wind = num(&current["windSpeed"]);
    if let Some(w) = &r.wind {
        let calm = w.speed.round() < 1.0;
        current["windSpeed"] = whole(w.speed);
        current["windDir"] = w.from.filter(|_| !calm).map_or(Value::Null, |d| compass(&json!(d)));
        current["windGust"] = w.gust.map_or(Value::Null, whole);
        wind = Some(w.speed);
    }
    current["feelsLike"] = feels(Some(r.temp), wind, num(&current["humidity"]));
    if let Some(p) = r.pressure {
        current["pressure"] = json!(round_to(p, 2));
    }
    if let Some(v) = r.visibility {
        // Stations report quarter and sixteenth miles in fog; those are shown as reported.
        let miles = round_to(v, 2);
        current["visibility"] = json!(if miles > 10.0 { miles.round() } else { miles });
    }
    current["observedAt"] = json!(iso(r.at));
    current["station"] = json!({ "id": r.station.id, "name": r.station.name, "miles": round_to(r.station.km / 1.609344, 1) });
}

// ---------------------------------------------------------------- the state

/// The conditions right now: a station's report where there is one, laid over the model's.
fn build_current(om: Option<&Value>, hourly: &[Value], om_hour: Option<usize>, reading: Option<&Reading>) -> Value {
    let mut current = modelled_current(om, hourly, om_hour);
    if let Some(r) = reading.filter(|_| current.is_object()) {
        measure(&mut current, r);
    }
    current
}

/// Open-Meteo's account of the present quarter of an hour, or the forecast for this hour when
/// Open-Meteo did not answer.
fn modelled_current(om: Option<&Value>, hourly: &[Value], om_hour: Option<usize>) -> Value {
    let h0 = hourly.first();
    if let Some((om, c)) = om.and_then(|o| Some((o, o.get("current")?))).filter(|(_, c)| num(&c["temperature_2m"]).is_some()) {
        let oh = &om["hourly"];
        let mut visibility = Value::Null;
        if let Some(v) = om_hour.and_then(|i| num(&at(oh, "visibility", i))) {
            let feet = om["hourly_units"]["visibility"].as_str() == Some("ft");
            visibility = miles_shown(v / if feet { 5280.0 } else { 1609.344 });
        }
        // The picture and the words beside it describe the same reading.
        let (icon, words) = wmo(code_of(&c["weather_code"]));
        let (icon, condition) = match h0.filter(|_| words.is_empty()) {
            Some(h) => (h["icon"].clone(), h["condition"].clone()),
            None => (json!(icon), json!(words)),
        };
        return json!({
            "temp": round(&c["temperature_2m"]),
            "feelsLike": feels(num(&c["temperature_2m"]), num(&c["wind_speed_10m"]), num(&c["relative_humidity_2m"])),
            "condition": condition, "icon": icon, "isDay": num(&c["is_day"]) == Some(1.0),
            "humidity": opt(num(&c["relative_humidity_2m"])),
            "dewPoint": match om_hour { Some(i) => round(&at(oh, "dew_point_2m", i)), None => h0.map(|h| h["dewPoint"].clone()).unwrap_or(Value::Null) },
            "windSpeed": round(&c["wind_speed_10m"]), "windGust": round(&c["wind_gusts_10m"]),
            "windDir": compass(&c["wind_direction_10m"]),
            "pressure": opt(num(&c["pressure_msl"]).map(|p| round_to(p * 0.02953, 2))),
            "visibility": visibility,
            "uvIndex": om_hour.map(|i| round(&at(oh, "uv_index", i))).unwrap_or(Value::Null),
            "observedAt": null, "station": null,
        });
    }
    match h0 {
        Some(h) => json!({
            "temp": h["temp"], "feelsLike": h["feelsLike"], "condition": h["condition"], "icon": h["icon"],
            "isDay": h["isDay"], "humidity": h["humidity"], "dewPoint": h["dewPoint"], "windSpeed": h["windSpeed"],
            "windGust": null, "windDir": h["windDir"], "pressure": null, "visibility": null, "uvIndex": null,
            "observedAt": null, "station": null,
        }),
        None => Value::Null,
    }
}

/// Make the first hourly row say exactly what the current conditions say, and make sure
/// there is a row for the hour we are in.
fn sync_now_row(hourly: &mut Vec<Value>, current: &Value, now: i64) {
    let hour_start = now.div_euclid(HOUR_MS) * HOUR_MS;
    let Some(first) = hourly.first().and_then(|h| time_of(h, "time")) else { return };
    if !current["temp"].is_number() {
        return;
    }
    if first > hour_start {
        hourly.insert(0, json!({ "time": iso(hour_start), "precipProb": null, "precipAmount": null, "snowAmount": null }));
        hourly.truncate(48);
    }
    for key in NOW_KEYS {
        hourly[0][key] = current[key].clone();
    }
}

/// UTC offset of the location in seconds: Open-Meteo states it; otherwise read it off an NWS time.
fn utc_offset(nws: Option<&NwsData>, om: Option<&Value>) -> i32 {
    if let Some(o) = om.and_then(|o| num(&o["utc_offset_seconds"])) {
        return o as i32;
    }
    nws.and_then(|n| n.daily.first().or(n.hourly.first()))
        .and_then(|p| p["startTime"].as_str())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.offset().local_minus_utc())
        .unwrap_or(0)
}

fn today_of(day: Option<&Value>, summary: &str) -> Value {
    day.map(|d| json!({ "high": d["high"], "low": d["low"], "sunrise": d["sunrise"], "sunset": d["sunset"], "summary": summary })).unwrap_or(Value::Null)
}

/// Build the `WeatherState` for a place. Returns `None` when neither forecast source answered.
/// `loc` is `{ zip, city, state, lat, lon }`. `reading` is the report of a nearby station, when
/// one is close and fresh enough to stand for "now" (see `read_station`). `previous` is the
/// state built last time for the same place (or null): its alerts are kept when the alerts call
/// failed, and so is the high the Weather Service gave for today.
pub fn build_state(loc: &Value, nws: Option<&NwsData>, om: Option<&Value>, reading: Option<&Reading>, now: i64, previous: &Value) -> Option<Value> {
    // The alerts call stands on its own: it can succeed when the forecast calls did not.
    let forecast = nws.filter(|n| !n.daily.is_empty() || !n.hourly.is_empty());
    if forecast.is_none() && om.is_none() {
        return None;
    }
    let offset = utc_offset(forecast, om);
    let time_zone = forecast
        .and_then(|n| n.time_zone.clone())
        .or_else(|| om.and_then(|o| o["timezone"].as_str().map(String::from)))
        .or_else(|| previous["location"]["timeZone"].as_str().map(String::from))
        .unwrap_or_else(|| "America/Chicago".into());
    let mut hourly = build_hourly(forecast, om, now);
    let (mut daily, nws_high) = build_daily(forecast, om, now, offset, previous);
    let steps = build_minutely(om, now);
    let om_hour = om.and_then(|o| {
        let key = now.div_euclid(HOUR_MS) * 3600;
        o["hourly"]["time"].as_array()?.iter().position(|t| num(t).map(|n| n as i64) == Some(key))
    });
    let current = build_current(om, &hourly, om_hour, reading);
    for h in &mut hourly {
        if let Some(o) = h.as_object_mut() {
            o.remove("dewPoint");
        }
    }
    sync_now_row(&mut hourly, &current, now);
    let next = build_next_precip(&steps, &hourly, now, offset, &current);

    // Today's range always contains the temperature it is right now.
    let today_date = local_date(now, offset);
    let today_row = daily.iter().position(|d| d["date"] == today_date.as_str());
    if let (Some(i), Some(temp)) = (today_row, num(&current["temp"])) {
        if num(&daily[i]["high"]).map_or(false, |high| temp > high) {
            daily[i]["high"] = current["temp"].clone();
        }
        if num(&daily[i]["low"]).map_or(false, |low| temp < low) {
            daily[i]["low"] = current["temp"].clone();
        }
    }
    let summary = forecast.and_then(|n| n.daily.first()).and_then(|p| p["detailedForecast"].as_str()).unwrap_or("");
    let today = today_of(today_row.map(|i| &daily[i]), summary);

    let mut missing = Vec::new();
    if forecast.is_none() {
        missing.push("The National Weather Service");
    }
    if om.is_none() {
        missing.push("Open-Meteo");
    }
    let whole = forecast.is_some_and(|n| !n.daily.is_empty() && !n.hourly.is_empty());
    let error = if !missing.is_empty() {
        json!(format!("{} did not respond. Showing what is available.", missing.join(" and ")))
    } else if !whole {
        json!("The National Weather Service sent only part of its forecast. Showing what is available.")
    } else {
        Value::Null
    };
    let mut location = loc.clone();
    if let Some(o) = location.as_object_mut() {
        o.insert("timeZone".into(), json!(time_zone));
    }
    // When the alerts call failed, what was known is kept (minus what has ended since) together
    // with the time it was learned, so the windows can say when alerts could not be checked.
    let (alerts, alerts_at) = match nws.and_then(|n| n.alerts.as_ref()) {
        Some(features) => (build_alerts(features, now), json!(iso(now))),
        None => (previous["alerts"].as_array().into_iter().flatten().filter(|a| !alert_over(a, now)).cloned().collect(), previous["alertsAt"].clone()),
    };
    Some(json!({
        "status": "ok",
        "error": error,
        "stale": false,
        "updatedAt": iso(now),
        "utcOffset": offset,
        "sources": { "nws": whole, "nwsDaily": forecast.is_some_and(|n| !n.daily.is_empty()), "openMeteo": om.is_some(), "alerts": alerts_checked(&alerts_at, now) },
        "location": location,
        "current": current,
        "today": today,
        "nextPrecip": next,
        "minutely": steps_json(&steps),
        "hourly": hourly,
        "daily": daily,
        "outlook": build_outlook(om, now, offset),
        "alerts": alerts,
        "alertsAt": alerts_at,
        "radar": nws.and_then(|n| radar_page(n.radar.as_deref()?)).map(Value::from).unwrap_or(previous["radar"].clone()),
        "nwsHigh": nws_high,
    }))
}

/// How long the last forecast of a service that does not answer stands in for a new one.
pub const KEEP_MS: i64 = 2 * HOUR_MS;
/// A report of the conditions older than this says nothing about now.
const NOW_KEEPS_MS: i64 = 30 * 60_000;

/// When the parts of a forecast were sent that are shown again because their service did not
/// answer this time.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Kept {
    pub daily: Option<i64>,
    pub hourly: Option<i64>,
    pub open_meteo: Option<i64>,
}

/// Take out of an Open-Meteo answer of `age` what no longer holds.
pub fn outdate(om: &mut Value, age: i64) {
    if let Some(o) = om.as_object_mut().filter(|_| age > NOW_KEEPS_MS) {
        o.remove("current");
    }
}

/// Say of a state which parts of it are from an earlier answer. The service still counts as
/// missing, so it is soon asked again.
pub fn with_kept(state: &Value, kept: &Kept) -> Value {
    let mut out = state.clone();
    let offset = state["utcOffset"].as_i64().unwrap_or(0) as i32;
    let mut said = Vec::new();
    if let Some(at) = kept.daily.or(kept.hourly) {
        let from = clock(at, offset);
        out["sources"]["nws"] = json!(false);
        said.push(if kept.daily.is_some() && kept.hourly.is_some() {
            format!("The National Weather Service did not respond. Its forecast from {from} is shown.")
        } else {
            format!("The National Weather Service sent only part of its forecast. The rest is from {from}.")
        });
    }
    if let Some(at) = kept.open_meteo {
        out["sources"]["openMeteo"] = json!(false);
        said.push(format!("Open-Meteo did not respond. Its forecast from {} is shown.", clock(at, offset)));
    }
    if !said.is_empty() {
        said.extend(state["error"].as_str().map(String::from));
        out["error"] = json!(said.join(" "));
    }
    out
}

/// The same state with the answer of an alerts-only check put in: alerts are asked for more
/// often than the forecast, because a warning should not wait for the next refresh.
pub fn with_alerts(state: &Value, features: &[Value], now: i64) -> Value {
    let mut next = state.clone();
    if next["status"] == "ok" {
        next["alerts"] = json!(build_alerts(features, now));
        next["alertsAt"] = json!(iso(now));
        next["sources"]["alerts"] = json!(true);
    }
    next
}

/// Bring a state built earlier up to `now` without new data, so the display follows the clock
/// and not the last fetch: hours that have passed are dropped, the "Now" row and the rain
/// heads-up are worked out again, alerts that have ended are removed and the days roll over at
/// local midnight. Always called on the state as it was built, never on its own result.
/// Returns `None` when nothing needs to change.
pub fn advance(state: &Value, now: i64) -> Option<Value> {
    if state["status"] != "ok" || !state["current"].is_object() {
        return None;
    }
    let offset = num(&state["utcOffset"])? as i32;
    let list = |key: &str| state[key].as_array().cloned().unwrap_or_default();
    let mut next = state.clone();

    let mut hourly = list("hourly");
    hourly.retain(|h| time_of(h, "time").map_or(false, |t| t + HOUR_MS > now));
    let mut current = state["current"].clone();
    if now - time_of(state, "updatedAt").unwrap_or(now) >= 90 * 60_000 {
        // No news for a good while: the forecast for this hour is a better account of "now"
        // than a reading from hours ago (and it knows whether the sun is up).
        if let Some(h) = hourly.first().filter(|h| time_of(h, "time").map_or(false, |t| t <= now)) {
            for key in NOW_KEYS {
                current[key] = h[key].clone();
            }
            for key in READING_KEYS {
                current[key] = Value::Null;
            }
            // A forecast is not a measurement: the station is no longer named beside it.
            for key in ["observedAt", "station"] {
                if !current[key].is_null() {
                    current[key] = Value::Null;
                }
            }
        }
    }
    sync_now_row(&mut hourly, &current, now);

    let mut steps = steps_of(state);
    steps.retain(|s| s.ms + STEP_MS > now);
    let mut alerts = list("alerts");
    alerts.retain(|a| !alert_over(a, now));
    sort_alerts(&mut alerts, now); // one that was still to come may have begun

    let today = local_date(now, offset);
    let mut daily = list("daily");
    daily.retain(|d| d["date"].as_str().map_or(false, |date| date >= today.as_str()));
    if state["daily"][0]["date"] != today.as_str() {
        let row = daily.first_mut().filter(|d| d["date"] == today.as_str());
        next["today"] = today_of(row.as_deref(), "");
        if let Some(d) = row {
            let text = |k: &str| d[k].as_str().filter(|s| !s.is_empty()).map(String::from);
            next["today"]["summary"] = json!(text("dayText").or(text("nightText")).unwrap_or_default());
            d["name"] = json!("Today");
        }
    }

    next["nextPrecip"] = build_next_precip(&steps, &hourly, now, offset, &current);
    next["minutely"] = steps_json(&steps);
    next["current"] = current;
    next["hourly"] = json!(hourly);
    next["daily"] = json!(daily); // after midnight its last day is the first of `outlook`, until the next refresh
    next["alerts"] = json!(alerts);
    next["sources"]["alerts"] = json!(alerts_checked(&state["alertsAt"], now));
    (next != *state).then_some(next)
}

/// Which of `alerts` deserve a notification, and the record to keep so that none is announced
/// twice. `seen` is that record from last time: `{ id, event, severity }` entries (plain id
/// strings written by earlier versions are understood). The Weather Service re-issues an alert
/// under a new id whenever it updates it; a re-issue is only news when the event has a new
/// name or has become more severe.
///
/// At most `limit` are announced at once; any further news is left out of the record, so the
/// next check announces it instead of losing it.
pub fn alerts_to_announce(alerts: &[Value], seen: &[Value], limit: usize) -> (Vec<Value>, Vec<Value>) {
    alerts_to_tell(alerts, seen, limit, false, false)
}

/// `alerts_to_announce` for someone who wants to hear of warnings only (`warnings_only`), or who is
/// asleep (`quiet`). Warnings always come through. In quiet hours other news is left out of the
/// record, so it is announced in the morning if it still matters then.
pub fn alerts_to_tell(alerts: &[Value], seen: &[Value], limit: usize, warnings_only: bool, quiet: bool) -> (Vec<Value>, Vec<Value>) {
    let id_of = |s: &Value| s.as_str().or(s["id"].as_str()).map(String::from);
    let known = |id: &str| seen.iter().find(|s| id_of(s).as_deref() == Some(id));
    let mut news = Vec::new();
    let mut record: Vec<Value> = Vec::new();
    for a in alerts {
        let Some(id) = a["id"].as_str() else { continue };
        if known(id).is_none() {
            let mut earlier = a["replaces"].as_array().into_iter().flatten().filter_map(|r| known(r.as_str()?));
            if earlier.all(|e| e["event"].is_string() && (e["event"] != a["event"] || rank(&a["severity"], &SEVERITY) < rank(&e["severity"], &SEVERITY))) {
                let wanted = is_warning(a) || !warnings_only;
                if wanted && (news.len() >= limit || (quiet && !is_warning(a))) {
                    continue;
                }
                if wanted {
                    news.push(a.clone());
                }
            }
        }
        record.push(json!({ "id": id, "event": a["event"], "severity": a["severity"] }));
    }
    // Earlier entries stay (another place's alerts, and the ones the next re-issue will name),
    // behind the current ones, without growing for ever.
    for s in seen {
        if let Some(id) = id_of(s).filter(|id| !record.iter().any(|r| r["id"] == id.as_str())) {
            record.push(if s.is_object() { s.clone() } else { json!({ "id": id }) });
        }
    }
    record.truncate(80);
    (news, record)
}

/// How long before rain or snow starts it is announced, and how long after that the place is left alone.
const RAIN_NOTICE_MS: i64 = 17 * 60_000;
pub const RAIN_NOTICE_REST_MS: i64 = 2 * HOUR_MS;

/// Title and text of the notification for rain or snow about to start ("Rain in 15 min" / "Around
/// 6:45 PM, until about 8 PM · Springfield, IL"). Only what the 15-minute model times and the
/// Weather Service does not doubt is worth one, and only from a forecast that is not old.
pub fn rain_notice(state: &Value, place: &str, now: i64) -> Option<(String, String)> {
    let next = &state["nextPrecip"];
    let start = time_of(next, "startsAt").filter(|t| (1..=RAIN_NOTICE_MS).contains(&(t - now)))?;
    if next["certainty"] != "timed" || now - time_of(state, "updatedAt")? > 45 * 60_000 {
        return None;
    }
    let offset = num(&state["utcOffset"]).unwrap_or(0.0) as i32;
    let until = time_of(next, "endsAt").map(|t| format!(", until about {}", clock(t, offset))).unwrap_or_default();
    let title = format!("{} in {} min", kind_word(next["kind"].as_str().unwrap_or("")), minutes_shown((start - now) as f64 / 60_000.0));
    Some((title, format!("Around {}{until}{}", clock(start, offset), if place.is_empty() { String::new() } else { format!(" · {place}") })))
}

/// Title and text of the notification for an alert:
/// "Winter Storm Warning" / "Until Wed 6 AM · Springfield, IL"; a statement leads with its topic:
/// "Special Weather Statement" / "Patchy dense fog · Until 10 AM · Springfield, IL".
pub fn alert_notice(alert: &Value, place: &str, now: i64, offset: i32) -> (String, String) {
    alert_notice_in(alert, place, now, offset, "")
}

/// `alert_notice` for a place in `time_zone` (as the Weather Service names it, "America/Chicago"),
/// so that a time past a daylight-saving change reads in the offset in force then.
pub fn alert_notice_in(alert: &Value, place: &str, now: i64, offset: i32, time_zone: &str) -> (String, String) {
    let when = |ms: i64| {
        let at = offset_at(time_zone, offset, now, ms);
        let day = if local_date(ms, at) == local_date(now, offset) { String::new() } else { format!("{} ", weekday_of(ms, at)) };
        format!("{day}{}", clock(ms, at))
    };
    let onset = time_of(alert, "onset").filter(|t| *t > now + 10 * 60_000);
    let ends = time_of(alert, "ends").filter(|t| *t > now);
    let timing = match (onset, ends) {
        (Some(o), Some(e)) => format!("From {} until {}", when(o), when(e)),
        (Some(o), None) => format!("From {}", when(o)),
        (None, Some(e)) => format!("Until {}", when(e)),
        (None, None) => "In effect now".to_string(),
    };
    let title = alert["event"].as_str().filter(|s| !s.is_empty()).unwrap_or("Weather Alert").to_string();
    let lead: Vec<&str> = ["topic", "amount"].iter().filter_map(|k| alert[*k].as_str().filter(|t| !t.is_empty())).collect();
    let timing = if lead.is_empty() { timing } else { format!("{} · {timing}", lead.join(" · ")) };
    (title, if place.is_empty() { timing } else { format!("{timing} · {place}") })
}

/// The state shown before any data exists (`status` is "loading" or "error").
pub fn empty_state(status: &str, error: Option<&str>, loc: Option<&Value>) -> Value {
    let location = loc.map(|l| {
        let mut l = l.clone();
        if let Some(o) = l.as_object_mut() {
            o.entry("timeZone").or_insert(json!("UTC"));
        }
        l
    });
    json!({
        "status": status, "error": error, "stale": false, "updatedAt": null,
        "sources": { "nws": false, "nwsDaily": false, "openMeteo": false, "alerts": false },
        "location": location, "current": null, "today": null,
        "nextPrecip": { "kind": null, "certainty": null, "isNow": false, "startsAt": null, "endsAt": null, "minutesUntil": null, "chance": null, "headline": "" },
        "minutely": [], "hourly": [], "daily": [], "outlook": [], "alerts": [],
    })
}
