//! What the app shows must never contradict itself, must follow the clock, and must survive
//! whatever the services send. Each test here is one of those promises.
use serde_json::{json, Value};
use weathadock_core::weather::{
    alerts_to_tell, rain_notice, read_spread, spread_due, with_spread,
    advance, alert_amount, alert_notice, alert_notice_in, alert_topic, offset_at, place_from_geocoder, state_abbreviation, alerts_to_announce, build_state, feels_like, ground_elevation, icon_from_text, nearby_stations, read_station, with_alerts, NwsData, Reading, Station,
};

const HOUR: i64 = 3_600_000;
const MIN: i64 = 60_000;
const OFFSET: i64 = -6 * HOUR; // Central Standard Time
/// Wednesday 18 November 2026, 2:07 PM in Chicago.
const NOW: i64 = 1_795_032_420_000;

fn place() -> Value {
    json!({ "zip": "60601", "city": "Chicago", "state": "IL", "lat": 41.8858, "lon": -87.6181 })
}

/// "2026-11-18T14:00:00-06:00" for a time in milliseconds.
fn local_iso(ms: i64) -> String {
    let s = chrono::DateTime::from_timestamp_millis(ms + OFFSET).unwrap().format("%Y-%m-%dT%H:%M:%S").to_string();
    format!("{s}-06:00")
}

fn hour_start(ms: i64) -> i64 {
    ms.div_euclid(HOUR) * HOUR
}

/// An Open-Meteo answer: 55°F and clear now, 72 dry hours, 48 dry 15-minute steps.
fn open_meteo(now: i64) -> Value {
    let h0 = hour_start(now) / 1000;
    let hours: Vec<i64> = (0..72).map(|i| h0 + i * 3600).collect();
    let steps: Vec<i64> = (0..48).map(|i| now.div_euclid(900_000) * 900 + i * 900).collect();
    let midnight = ((now + OFFSET).div_euclid(24 * HOUR) * 24 * HOUR - OFFSET) / 1000;
    let days: Vec<i64> = (0..8).map(|i| midnight + i * 86_400).collect();
    json!({
        "timezone": "America/Chicago", "utc_offset_seconds": -21600, "hourly_units": { "visibility": "ft" },
        "current": { "temperature_2m": 55.2, "relative_humidity_2m": 40, "is_day": 1, "precipitation": 0, "weather_code": 0,
            "pressure_msl": 1016, "wind_speed_10m": 6.0, "wind_direction_10m": 270, "wind_gusts_10m": 12 },
        "minutely_15": { "time": steps, "precipitation": vec![0.0; 48], "snowfall": vec![0.0; 48], "weather_code": vec![0; 48] },
        "hourly": { "time": hours, "temperature_2m": vec![54.0; 72], "relative_humidity_2m": vec![40; 72], "dew_point_2m": vec![31.0; 72],
            "precipitation_probability": vec![0; 72], "precipitation": vec![0.0; 72], "weather_code": vec![0; 72],
            "wind_speed_10m": vec![6.0; 72], "wind_direction_10m": vec![270; 72], "visibility": vec![52800; 72], "uv_index": vec![2.0; 72],
            "is_day": (0..72).map(|i| { let h = ((h0 + i * 3600) * 1000 + OFFSET).div_euclid(HOUR).rem_euclid(24); i64::from((7..17).contains(&h)) }).collect::<Vec<_>>() },
        "daily": { "time": days, "weather_code": vec![0; 8], "temperature_2m_max": vec![57.0; 8], "temperature_2m_min": vec![39.0; 8],
            "sunrise": days.iter().map(|d| d + 7 * 3600).collect::<Vec<_>>(), "sunset": days.iter().map(|d| d + 17 * 3600).collect::<Vec<_>>(),
            "precipitation_probability_max": vec![0; 8] },
    })
}

fn period(start: i64, hours: i64, day: bool, temp: i64, words: &str) -> Value {
    json!({ "startTime": local_iso(start), "endTime": local_iso(start + hours * HOUR), "isDaytime": day, "temperature": temp,
        "probabilityOfPrecipitation": { "value": 10 }, "shortForecast": words,
        "detailedForecast": format!("{words}, with a {} around {temp}.", if day { "high" } else { "low" }) })
}

/// 48 NWS hourly rows from the hour of `now`, 54°F, the given words and chance of precipitation.
fn nws_hours(now: i64, words: &str, chance: i64) -> Vec<Value> {
    (0..48)
        .map(|i| json!({ "startTime": local_iso(hour_start(now) + i * HOUR), "isDaytime": true, "temperature": 54, "windSpeed": "5 mph",
            "windDirection": "W", "shortForecast": words, "probabilityOfPrecipitation": { "value": chance }, "relativeHumidity": { "value": 45 }, "dewpoint": { "value": 0 } }))
        .collect()
}

/// A Weather Service answer at 2 PM: this afternoon, tonight, tomorrow and tomorrow night.
fn nws(now: i64) -> NwsData {
    let two_pm = hour_start(now);
    NwsData {
        time_zone: Some("America/Chicago".into()),
        daily: vec![
            period(two_pm, 4, true, 57, "Sunny"),
            period(two_pm + 4 * HOUR, 12, false, 41, "Mostly Clear"),
            period(two_pm + 16 * HOUR, 12, true, 60, "Partly Sunny"),
            period(two_pm + 28 * HOUR, 12, false, 44, "Mostly Cloudy"),
        ],
        hourly: nws_hours(now, "Sunny", 5),
        alerts: Some(vec![]),
        elevation: Some(181.0),
        radar: Some("KLOT".into()),
    }
}

fn alert(id: &str, event: &str, severity: &str, ends: i64) -> Value {
    json!({ "properties": { "id": id, "status": "Actual", "messageType": "Alert", "event": event, "severity": severity, "urgency": "Expected",
        "certainty": "Likely", "headline": format!("{event} in effect"), "onset": local_iso(NOW - HOUR), "ends": local_iso(ends), "expires": local_iso(ends) } })
}

fn state(nws: Option<&NwsData>, om: Option<&Value>, now: i64) -> Value {
    build_state(&place(), nws, om, None, now, &Value::Null).expect("a state")
}

fn assert_now_row_matches(s: &Value) {
    for key in ["temp", "feelsLike", "icon", "isDay", "condition", "windSpeed", "windDir", "humidity"] {
        assert_eq!(s["hourly"][0][key], s["current"][key], "the Now column and the current conditions disagree on {key}");
    }
}

// ---------------------------------------------------------------- one source per thing shown

#[test]
fn the_now_column_says_what_the_current_conditions_say() {
    let (n, o) = (nws(NOW), open_meteo(NOW));
    for s in [state(Some(&n), Some(&o), NOW), state(None, Some(&o), NOW), state(Some(&n), None, NOW)] {
        assert_now_row_matches(&s);
        assert_eq!(s["hourly"][0]["time"], "2026-11-18T20:00:00.000Z");
    }
}

#[test]
fn the_current_picture_and_words_come_from_the_same_reading() {
    let (n, mut o) = (nws(NOW), open_meteo(NOW));
    o["current"]["weather_code"] = json!(3);
    let s = state(Some(&n), Some(&o), NOW);
    assert_eq!((s["current"]["icon"].as_str(), s["current"]["condition"].as_str()), (Some("cloudy"), Some("Cloudy")));
    // A code with no words: fall back to the forecast for this hour for both, not for one.
    o["current"]["weather_code"] = json!(4);
    let s = state(Some(&n), Some(&o), NOW);
    assert_eq!((s["current"]["icon"].as_str(), s["current"]["condition"].as_str()), (Some("clear"), Some("Sunny")));
}

#[test]
fn forecast_pictures_follow_the_forecast_words() {
    let (mut n, mut o) = (nws(NOW), open_meteo(NOW));
    // Open-Meteo calls every hour and day rain; the Weather Service's words say otherwise.
    o["hourly"]["weather_code"] = json!(vec![63; 72]);
    o["daily"]["weather_code"] = json!(vec![63; 8]);
    n.hourly[3]["shortForecast"] = json!("Mostly Cloudy");
    let s = state(Some(&n), Some(&o), NOW);
    assert_eq!((s["hourly"][3]["icon"].as_str(), s["hourly"][3]["condition"].as_str()), (Some("cloudy"), Some("Mostly Cloudy")));
    assert_eq!((s["daily"][0]["icon"].as_str(), s["daily"][0]["condition"].as_str()), (Some("clear"), Some("Sunny")));
    assert_eq!((s["daily"][1]["icon"].as_str(), s["daily"][1]["condition"].as_str()), (Some("partly-cloudy"), Some("Partly Sunny")));
    // Days the Weather Service does not cover take both from Open-Meteo.
    let last = s["daily"].as_array().unwrap().last().unwrap();
    assert_eq!((last["icon"].as_str(), last["condition"].as_str()), (Some("rain"), Some("Rain")));
}

#[test]
fn it_is_not_sunny_after_sunset() {
    let (n, o) = (nws(NOW), open_meteo(NOW)); // every NWS hour says "Sunny"; the sun sets at 5 PM
    let s = state(Some(&n), Some(&o), NOW);
    let five_pm = &s["hourly"][3];
    assert_eq!((five_pm["isDay"].as_bool(), five_pm["condition"].as_str(), five_pm["icon"].as_str()), (Some(false), Some("Clear"), Some("clear")));
    assert_eq!(s["hourly"][2]["condition"], "Sunny");
}

#[test]
fn pictures_for_weather_service_wording() {
    for (words, icon) in [
        ("Sunny", "clear"), ("Clear", "clear"), ("Mostly Sunny", "mostly-clear"), ("Mostly Clear", "mostly-clear"),
        ("Partly Sunny", "partly-cloudy"), ("Partly Cloudy", "partly-cloudy"), ("Mostly Cloudy", "cloudy"), ("Cloudy", "cloudy"),
        ("Increasing Clouds", "partly-cloudy"), ("Gradual Clearing", "partly-cloudy"), ("Patchy Fog", "fog"), ("Haze", "fog"),
        ("Breezy", "wind"), ("Sunny And Breezy", "clear"), ("Patchy Drizzle", "drizzle"), ("Light Rain", "rain"),
        ("Scattered Showers", "rain"), ("Heavy Rain", "heavy-rain"), ("Light Snow Likely", "snow"), ("Blowing Snow", "snow"),
        ("Rain And Snow", "sleet"), ("Freezing Rain", "sleet"), ("Wintry Mix", "sleet"), ("Showers And Thunderstorms Likely", "thunderstorm"),
        ("Slight Chance Rain Showers", "rain"), ("Isolated Showers", "rain"), ("Hot", "clear"), ("", "clear"),
        // Two parts: the more telling one stands for the period...
        ("Sunny then Chance Showers", "rain"), ("Chance Rain then Mostly Cloudy", "rain"), ("Patchy Fog then Mostly Sunny", "fog"),
        ("Rain Likely then Chance Snow", "snow"),
        // ...but a slight chance never outweighs what the rest of the period is like.
        ("Mostly Clear then Slight Chance Rain And Snow", "mostly-clear"), ("Mostly Sunny then Isolated Showers", "mostly-clear"),
        ("Slight Chance Showers then Mostly Sunny", "mostly-clear"), ("Rain Likely then Slight Chance Snow", "rain"),
        ("Slight Chance Snow then Slight Chance Rain", "snow"),
    ] {
        assert_eq!(icon_from_text(words), icon, "{words:?}");
    }
}

#[test]
fn feels_like_the_way_the_weather_service_reports_it() {
    let f = |t: f64, wind: f64, rh: f64| feels_like(t, Some(wind), Some(rh)).round() as i64;
    // Wind chill chart values.
    assert_eq!((f(30.0, 10.0, 50.0), f(0.0, 15.0, 50.0), f(40.0, 5.0, 50.0), f(-10.0, 30.0, 50.0)), (21, -19, 36, -39));
    // Calm air, or mild air, feels like what it is.
    assert_eq!((f(30.0, 3.0, 50.0), f(65.0, 25.0, 90.0), f(79.0, 0.0, 100.0)), (30, 65, 79));
    // Heat index chart values.
    assert_eq!((f(80.0, 0.0, 40.0), f(90.0, 5.0, 70.0), f(100.0, 5.0, 55.0)), (80, 106, 124));
    assert!(feels_like(95.0, None, Some(10.0)) < 95.0, "very dry heat feels a little cooler");
    assert_eq!(feels_like(20.0, None, None), 20.0);
    for (t, w, h) in [(f64::MAX, 1e9, 500.0), (-459.0, 300.0, -5.0), (120.0, 0.0, 100.0)] {
        assert!(feels_like(t, Some(w), Some(h)).is_finite());
    }
}

#[test]
fn todays_range_contains_the_temperature_right_now() {
    let (n, mut o) = (nws(NOW), open_meteo(NOW));
    o["current"]["temperature_2m"] = json!(61.4); // warmer than the forecast high of 57
    let s = state(Some(&n), Some(&o), NOW);
    assert_eq!((s["current"]["temp"].as_i64(), s["today"]["high"].as_i64(), s["daily"][0]["high"].as_i64()), (Some(61), Some(61), Some(61)));
    assert_eq!(s["nwsHigh"], json!({ "date": "2026-11-18", "value": 57 }));
    o["current"]["temperature_2m"] = json!(38.0); // colder than tonight's forecast low of 41
    assert_eq!(state(Some(&n), Some(&o), NOW)["today"]["low"], 38);
}

// ---------------------------------------------------------------- the rain heads-up

#[test]
fn never_dry_beside_an_hour_the_forecast_calls_likely_wet() {
    let (mut n, o) = (nws(NOW), open_meteo(NOW));
    let dry = state(Some(&n), Some(&o), NOW);
    assert_eq!(dry["nextPrecip"]["headline"], "Dry for the next 12 hours");
    for i in 3..6 {
        n.hourly[i]["probabilityOfPrecipitation"]["value"] = json!(70);
        n.hourly[i]["shortForecast"] = json!("Rain Likely");
    }
    let np = &state(Some(&n), Some(&o), NOW)["nextPrecip"];
    assert_eq!(np["headline"], "Rain likely around 5 PM (70%)");
    assert_eq!((np["kind"].as_str(), np["chance"].as_i64(), np["isNow"].as_bool()), (Some("rain"), Some(70), Some(false)));
    assert_eq!(np["certainty"], "likely");
}

#[test]
fn rain_the_model_misses_is_told_from_the_hourly_chance() {
    let (mut n, mut o) = (nws(NOW), open_meteo(NOW));
    for i in 2..5 {
        n.hourly[i]["probabilityOfPrecipitation"]["value"] = json!(85);
    }
    for i in 36..40 {
        o["minutely_15"]["precipitation"][i] = json!(0.05);
    }
    let np = state(Some(&n), Some(&o), NOW)["nextPrecip"].clone();
    assert_eq!((np["certainty"].as_str(), np["chance"].as_i64()), (Some("likely"), Some(85)), "{np}");
    // Within a likely stretch the model says when.
    for h in &mut n.hourly {
        h["probabilityOfPrecipitation"]["value"] = json!(85);
    }
    assert_eq!(state(Some(&n), Some(&o), NOW)["nextPrecip"]["certainty"], "timed");
}

#[test]
fn a_pause_is_not_the_end_of_the_rain() {
    let (mut n, mut o) = (nws(NOW), open_meteo(NOW));
    for h in &mut n.hourly {
        h["probabilityOfPrecipitation"]["value"] = json!(90);
    }
    let start = o["minutely_15"]["time"].as_array().unwrap().iter().position(|t| t.as_i64().unwrap() * 1000 > NOW).unwrap();
    for i in start..start + 3 {
        o["minutely_15"]["precipitation"][i] = json!(0.01);
    }
    for i in start + 5..start + 9 {
        o["minutely_15"]["precipitation"][i] = json!(0.2);
        o["minutely_15"]["weather_code"][i] = json!(95);
    }
    let np = state(Some(&n), Some(&o), NOW)["nextPrecip"].clone();
    assert_eq!((np["intensity"].as_str(), np["resumesKind"].as_str(), np["isNow"].as_bool()), (Some("light"), Some("storm"), Some(true)));
    let said = np["headline"].as_str().unwrap();
    assert!(said.starts_with("Light rain until ") && said.contains(", then thunderstorms around "), "{said}");
}

#[test]
fn the_headline_does_not_contradict_the_sky() {
    let (n, mut o) = (nws(NOW), open_meteo(NOW));
    o["current"]["weather_code"] = json!(71);
    let s = state(Some(&n), Some(&o), NOW);
    assert_eq!((s["current"]["condition"].as_str(), s["nextPrecip"]["headline"].as_str()), (Some("Light Snow"), Some("Light Snow now, only a trace")));
}

#[test]
fn part_of_a_forecast_is_not_the_whole() {
    let (mut n, o) = (nws(NOW), open_meteo(NOW));
    n.daily.clear();
    let s = state(Some(&n), Some(&o), NOW);
    assert_eq!((s["sources"]["nws"].as_bool(), s["sources"]["nwsDaily"].as_bool()), (Some(false), Some(false)));
    assert!(s["error"].as_str().unwrap().contains("only part"));
    let mut n = nws(NOW);
    n.hourly.clear();
    let s = state(Some(&n), Some(&o), NOW);
    assert_eq!((s["sources"]["nws"].as_bool(), s["sources"]["nwsDaily"].as_bool()), (Some(false), Some(true)));
}

#[test]
fn tonights_low_is_the_low_of_the_night_to_come() {
    let mut o = open_meteo(NOW);
    let hours = o["hourly"]["time"].as_array().unwrap().len();
    o["hourly"]["temperature_2m"] = json!(vec![48.0; hours]);
    o["current"]["temperature_2m"] = json!(50.0);
    for v in o["daily"]["temperature_2m_min"].as_array_mut().unwrap() {
        *v = json!(20.0); // this morning's
    }
    assert_eq!(state(None, Some(&o), NOW)["daily"][0]["low"], 48);
}

#[test]
fn a_rate_is_not_an_amount_and_two_spans_are_one() {
    let amount = weathadock_core::weather::alert_amount;
    assert_eq!(amount("Rainfall of 1 to 2 inches per hour."), "");
    assert_eq!(amount("Rainfall rates of 1 to 2 inches in an hour are possible."), "");
    assert_eq!(amount("Snow accumulations of 1 to 3 inches in the valleys and 8 to 14 inches above 6000 feet."), "Snow 1–14 in");
    assert_eq!(amount("Snow accumulations of 4 to 8 inches, with locally up to 12 inches."), "Snow 4–8 in");
    assert_eq!(amount("Snow accumulations of 4 to 8 inches and ice accumulations of 1 to 2 inches."), "Snow 4–8 in · ice 1–2 in");
}

#[test]
fn a_fair_chance_of_rain_is_not_called_dry() {
    let (mut n, o) = (nws(NOW), open_meteo(NOW));
    for (i, chance) in [(2, 20), (3, 45), (4, 45), (5, 30)] {
        n.hourly[i]["probabilityOfPrecipitation"]["value"] = json!(chance);
        n.hourly[i]["shortForecast"] = json!("Chance Rain Showers");
    }
    let np = &state(Some(&n), Some(&o), NOW)["nextPrecip"];
    assert_eq!(np["headline"], "Chance of rain around 5 PM (45%)", "the first of the wettest hours");
    assert_eq!((np["kind"].as_str(), np["certainty"].as_str(), np["chance"].as_i64()), (Some("rain"), Some("chance"), Some(45)));
    for i in 2..6 {
        n.hourly[i]["probabilityOfPrecipitation"]["value"] = json!(19);
    }
    assert_eq!(state(Some(&n), Some(&o), NOW)["nextPrecip"]["headline"], "Dry for the next 12 hours");
}

#[test]
fn rain_the_weather_service_does_not_expect_is_only_possible() {
    let (mut n, mut o) = (nws(NOW), open_meteo(NOW));
    for i in 8..12 {
        o["minutely_15"]["precipitation"][i] = json!(0.02);
    }
    let says = |n: &NwsData, o: &Value| state(Some(n), Some(o), NOW)["nextPrecip"].clone();
    let np = says(&n, &o);
    assert_eq!((np["headline"].as_str(), np["certainty"].as_str()), (Some("Rain possible around 3:45 PM"), Some("possible")));
    for h in &mut n.hourly {
        h["probabilityOfPrecipitation"]["value"] = json!(30);
    }
    let np = says(&n, &o);
    assert_eq!((np["headline"].as_str(), np["certainty"].as_str()), (Some("Light rain around 3:45 PM"), Some("timed")));
    // Nothing known about the chance is no reason to doubt the model.
    for h in &mut n.hourly {
        h["probabilityOfPrecipitation"]["value"] = Value::Null;
    }
    assert_eq!(says(&n, &o)["certainty"], "timed");
}

#[test]
fn snow_is_given_as_its_depth_in_the_hour_it_falls() {
    let (n, mut o) = (nws(NOW), open_meteo(NOW));
    let count = o["hourly"]["time"].as_array().unwrap().len();
    o["hourly"]["precipitation"] = json!(vec![0.0; count]);
    o["hourly"]["snowfall"] = json!(vec![0.0; count]);
    // Stamped two hours after the present one: it fell in the hour before that.
    let hour = hour_start(NOW) / 1000;
    let i = o["hourly"]["time"].as_array().unwrap().iter().position(|t| t.as_i64() == Some(hour + 7200)).unwrap();
    o["hourly"]["precipitation"][i] = json!(0.1);
    o["hourly"]["snowfall"][i] = json!(2.54);
    o["hourly_units"] = json!({ "snowfall": "cm" });
    for source in [Some(&n), None] {
        let s = state(source, Some(&o), NOW);
        assert_eq!((&s["hourly"][1]["precipAmount"], &s["hourly"][1]["snowAmount"]), (&json!(0.1), &json!(1.0)));
        assert!(s["hourly"][2]["snowAmount"].is_null(), "no snow is no amount");
    }
    o["hourly_units"] = json!({ "snowfall": "inch" });
    assert_eq!(state(Some(&n), Some(&o), NOW)["hourly"][1]["snowAmount"], 2.54);
}

#[test]
fn a_lone_trace_of_rain_is_not_announced() {
    let (n, mut o) = (nws(NOW), open_meteo(NOW));
    o["minutely_15"]["precipitation"][5] = json!(0.006);
    o["minutely_15"]["precipitation"][20] = json!(0.002);
    let s = state(Some(&n), Some(&o), NOW);
    assert_eq!(s["nextPrecip"]["headline"], "Dry for the next 12 hours");
    assert!(s["minutely"].as_array().unwrap().iter().all(|m| m["precip"] == 0.0 && m["kind"].is_null()), "no bar may be drawn under a dry headline");
    // Two wet steps, or one with real rain, are weather.
    o["minutely_15"]["precipitation"][6] = json!(0.006);
    assert_eq!(state(Some(&n), Some(&o), NOW)["nextPrecip"]["kind"], "rain");
    o["minutely_15"]["precipitation"][6] = json!(0.0);
    o["minutely_15"]["precipitation"][5] = json!(0.04);
    assert_eq!(state(Some(&n), Some(&o), NOW)["nextPrecip"]["headline"], "Rain possible around 3 PM");
}

#[test]
fn rain_is_timed_by_the_quarter_hour_it_fell_in() {
    // Open-Meteo stamps each 15-minute amount at the end of the quarter hour it fell in.
    let (n, mut o) = (nws(NOW), open_meteo(NOW));
    o["minutely_15"]["precipitation"][4] = json!(0.04); // stamped 3:00 PM: rain from 2:45 to 3:00
    let s = state(Some(&n), Some(&o), NOW);
    assert_eq!(s["nextPrecip"]["startsAt"], "2026-11-18T20:45:00.000Z");
    assert_eq!(s["nextPrecip"]["endsAt"], "2026-11-18T21:00:00.000Z");
}

#[test]
fn one_hour_is_singular() {
    let (n, mut o) = (nws(NOW), open_meteo(NOW));
    for key in ["time", "precipitation", "snowfall", "weather_code"] {
        o["minutely_15"][key].as_array_mut().unwrap().truncate(4);
    }
    assert_eq!(state(Some(&n), Some(&o), NOW)["nextPrecip"]["headline"], "Dry for the next hour");
}

// ---------------------------------------------------------------- today's high and low

#[test]
fn after_midnight_todays_low_is_the_low_of_the_night_in_progress() {
    let now = NOW + 11 * HOUR; // 1:07 AM on Thursday
    let one_am = hour_start(now);
    let days = |first: Value| NwsData {
        daily: vec![first, period(one_am + 5 * HOUR, 12, true, 60, "Sunny"), period(one_am + 17 * HOUR, 12, false, 46, "Mostly Cloudy")],
        hourly: nws_hours(now, "Mostly Clear", 5),
        ..nws(now)
    };
    let o = open_meteo(now);
    // Whether the service lists it as "Overnight" or still as last evening's "Tonight".
    for first in [period(one_am, 5, false, 42, "Mostly Clear"), period(one_am - 7 * HOUR, 12, false, 42, "Mostly Clear")] {
        let s = state(Some(&days(first)), Some(&o), now);
        assert_eq!(s["daily"][0]["date"], "2026-11-19");
        assert_eq!((s["today"]["low"].as_i64(), s["today"]["high"].as_i64()), (Some(42), Some(60)));
        assert_eq!(s["daily"][0]["nightText"], "Mostly Clear, with a low around 42.");
        assert_eq!(s["today"]["summary"], "Mostly Clear, with a low around 42.");
    }
    // Without end times the start hour decides.
    let mut n = days(period(one_am, 5, false, 42, "Mostly Clear"));
    for p in &mut n.daily {
        p.as_object_mut().unwrap().remove("endTime");
    }
    assert_eq!(state(Some(&n), Some(&o), now)["today"]["low"], 42);
}

#[test]
fn the_evening_keeps_the_high_the_day_was_given() {
    let (n, o) = (nws(NOW), open_meteo(NOW));
    let afternoon = state(Some(&n), Some(&o), NOW);
    assert_eq!(afternoon["today"]["high"], 57);
    // 7:07 PM: the daytime period has left the forecast, and Open-Meteo's figure for the day differs.
    let evening = NOW + 5 * HOUR;
    let mut later = nws(evening);
    later.daily.remove(0);
    later.daily[0] = period(hour_start(NOW) + 4 * HOUR, 12, false, 41, "Mostly Clear");
    let mut om = open_meteo(evening);
    om["daily"]["temperature_2m_max"] = json!(vec![52.0; 8]);
    om["current"]["temperature_2m"] = json!(45.0);
    let with_memory = build_state(&place(), Some(&later), Some(&om), None, evening, &afternoon).unwrap();
    assert_eq!((with_memory["today"]["high"].as_i64(), with_memory["today"]["low"].as_i64()), (Some(57), Some(41)));
    assert_eq!(with_memory["nwsHigh"], afternoon["nwsHigh"], "and it is remembered for the rest of the evening");
    assert_eq!(build_state(&place(), Some(&later), Some(&om), None, evening, &Value::Null).unwrap()["today"]["high"], 52);
    // The next day it is forgotten.
    let tomorrow = NOW + 29 * HOUR;
    let s = build_state(&place(), None, Some(&open_meteo(tomorrow)), None, tomorrow, &afternoon).unwrap();
    assert_eq!(s["today"]["high"], 57); // Open-Meteo's own figure, not a memory
    assert!(s["nwsHigh"].is_null());
}

#[test]
fn the_week_draws_the_night_as_night() {
    // Afternoon: today is a day with its own night picture.
    let s = state(Some(&nws(NOW)), Some(&open_meteo(NOW)), NOW);
    assert_eq!((s["daily"][0]["icon"].as_str(), s["daily"][0]["nightIcon"].as_str()), (Some("clear"), Some("mostly-clear")));
    assert!(s["daily"][0]["dayPart"].is_null(), "a day drawn as a day");
    assert_eq!(s["daily"][1]["nightIcon"], json!(icon_from_text("Mostly Cloudy")));
    // 7:07 PM: only tonight is left for today, so today is drawn as night (a moon, never a sun).
    let evening = NOW + 5 * HOUR;
    let mut later = nws(evening);
    later.daily.remove(0);
    later.daily[0] = period(hour_start(NOW) + 4 * HOUR, 12, false, 41, "Mostly Clear");
    let s = state(Some(&later), Some(&open_meteo(evening)), evening);
    assert_eq!((s["daily"][0]["condition"].as_str(), s["daily"][0]["dayPart"].as_bool()), (Some("Mostly Clear"), Some(false)));
    assert!(s["daily"][1]["dayPart"].is_null());
}

// ---------------------------------------------------------------- following the clock

#[test]
fn a_state_just_built_needs_no_advancing() {
    let (mut n, mut o) = (nws(NOW), open_meteo(NOW));
    n.alerts = Some(vec![alert("a1", "Wind Advisory", "Minor", NOW + 3 * HOUR)]);
    o["minutely_15"]["precipitation"][9] = json!(0.05);
    o["minutely_15"]["precipitation"][10] = json!(0.05);
    for s in [state(Some(&n), Some(&o), NOW), state(None, Some(&o), NOW), state(Some(&n), None, NOW)] {
        assert_eq!(advance(&s, NOW), None);
    }
}

#[test]
fn the_display_follows_the_clock_without_new_data() {
    let (mut n, mut o) = (nws(NOW), open_meteo(NOW));
    n.alerts = Some(vec![alert("short", "Dense Fog Advisory", "Minor", NOW + 2 * HOUR), alert("long", "Wind Advisory", "Minor", NOW + 9 * HOUR)]);
    for i in 0..48 {
        n.hourly[i]["temperature"] = json!(54 - i as i64);
        n.hourly[i]["probabilityOfPrecipitation"]["value"] = json!(60);
    }
    o["minutely_15"]["precipitation"][14] = json!(0.05); // stamped 5:30, so rain from 5:15 PM
    o["minutely_15"]["precipitation"][15] = json!(0.05);
    let built = state(Some(&n), Some(&o), NOW);
    assert_eq!(built["nextPrecip"]["headline"], "Rain around 5:15 PM");

    // 40 minutes on: the 2 PM hour is still the present one and the reading still stands.
    let s = advance(&built, NOW + 40 * 60_000).expect("the countdown moved");
    assert_eq!((s["hourly"][0]["time"].as_str(), s["current"]["temp"].as_i64()), (Some("2026-11-18T20:00:00.000Z"), Some(55)));
    assert_eq!(s["nextPrecip"]["headline"], "Rain around 5:15 PM");
    assert_now_row_matches(&s);

    // 3 hours on: 5:07 PM. Passed hours are gone, "Now" is the 5 PM forecast, the sun is down.
    let later = NOW + 3 * HOUR;
    let s = advance(&built, later).unwrap();
    assert_eq!(s["hourly"][0]["time"], "2026-11-18T23:00:00.000Z");
    assert_eq!((s["current"]["temp"].as_i64(), s["current"]["isDay"].as_bool(), s["current"]["condition"].as_str()), (Some(51), Some(false), Some("Clear")));
    assert!(s["current"]["uvIndex"].is_null() && s["current"]["pressure"].is_null(), "old readings are not passed off as current");
    assert_now_row_matches(&s);
    assert_eq!(s["hourly"].as_array().unwrap().len(), 45);
    assert_eq!(s["nextPrecip"]["headline"], "Rain starting in 10 min");
    assert!(s["minutely"].as_array().unwrap().iter().all(|m| m["time"].as_str().unwrap() >= "2026-11-18T23:00:00.000Z"));
    assert_eq!(s["alerts"].as_array().unwrap().len(), 1, "the advisory that ended at 4:07 PM is gone");
    assert_eq!(s["alerts"][0]["id"], "long");
    assert_eq!((s["updatedAt"].clone(), s["stale"].clone()), (built["updatedAt"].clone(), built["stale"].clone()));

    // Past midnight: Thursday is "Today".
    let s = advance(&built, NOW + 11 * HOUR).unwrap();
    assert_eq!((s["daily"][0]["date"].as_str(), s["daily"][0]["name"].as_str()), (Some("2026-11-19"), Some("Today")));
    assert_eq!((s["today"]["high"].as_i64(), s["today"]["low"].as_i64()), (Some(60), Some(44)));
    assert_eq!(s["today"]["summary"], "Partly Sunny, with a high around 60.");
    assert!(s["alerts"].as_array().unwrap().is_empty());

    // Days later nothing is left to show as a forecast, and nothing breaks.
    let s = advance(&built, NOW + 30 * 24 * HOUR).unwrap();
    assert!(s["hourly"].as_array().unwrap().is_empty() && s["daily"].as_array().unwrap().is_empty() && s["today"].is_null());
}

#[test]
fn only_a_real_forecast_is_advanced() {
    let loading = weathadock_core::weather::empty_state("loading", None, Some(&place()));
    assert_eq!(advance(&loading, NOW), None);
    assert_eq!(advance(&json!({ "status": "ok", "current": {} }), NOW), None, "states cached by earlier versions have no offset");
    assert_eq!(advance(&Value::Null, NOW), None);
}

// ---------------------------------------------------------------- alerts

#[test]
fn alerts_are_ordered_and_say_when_they_could_not_be_checked() {
    let (mut n, o) = (nws(NOW), open_meteo(NOW));
    let mut watch = alert("w", "Tornado Watch", "Severe", NOW + 5 * HOUR);
    watch["properties"]["urgency"] = json!("Future");
    let mut over = alert("old", "Flood Advisory", "Minor", NOW - 60_000);
    over["properties"]["references"] = json!([{ "identifier": "older" }]);
    let mut update = alert("u2", "Tornado Warning", "Severe", NOW + HOUR);
    update["properties"]["urgency"] = json!("Immediate");
    update["properties"]["references"] = json!([{ "identifier": "u1", "@id": "https://api.weather.gov/alerts/u1" }]);
    n.alerts = Some(vec![alert("m", "Wind Advisory", "Minor", NOW + 5 * HOUR), watch, over, update]);
    let s = state(Some(&n), Some(&o), NOW);
    let ids: Vec<&str> = s["alerts"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["u2", "w", "m"], "what asks for action first, ended ones dropped");
    assert_eq!(s["alerts"][0]["replaces"], json!(["u1", "https://api.weather.gov/alerts/u1"]));
    assert_eq!(s["sources"], json!({ "nws": true, "nwsDaily": true, "openMeteo": true, "alerts": true }));

    // The alerts call failed a few minutes later: what was known still counts as checked.
    let soon = NOW + 5 * 60_000;
    let without = NwsData { alerts: None, ..nws(soon) };
    let kept = build_state(&place(), Some(&without), Some(&open_meteo(soon)), None, soon, &s).unwrap();
    assert_eq!((kept["alerts"].as_array().unwrap().len(), kept["sources"]["alerts"].as_bool(), &kept["alertsAt"]), (3, Some(true), &s["updatedAt"]));
    assert_eq!(advance(&kept, soon + 16 * 60_000).unwrap()["sources"]["alerts"], false, "but not for ever");
    // Two hours of failures: keep what was known, minus what has ended since, and say so.
    let later = NOW + 2 * HOUR;
    let without_alerts = NwsData { alerts: None, ..nws(later) };
    let kept = build_state(&place(), Some(&without_alerts), Some(&open_meteo(later)), None, later, &s).unwrap();
    assert_eq!(kept["alerts"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect::<Vec<_>>(), ["w", "m"]);
    assert_eq!(kept["sources"]["alerts"], false);

    // The forecast calls failed but the alerts call worked: alerts still arrive.
    let only_alerts = NwsData { alerts: Some(vec![alert("x", "Wind Advisory", "Minor", NOW + HOUR)]), ..NwsData::default() };
    let s = state(Some(&only_alerts), Some(&o), NOW);
    assert_eq!(s["sources"], json!({ "nws": false, "nwsDaily": false, "openMeteo": true, "alerts": true }));
    assert_eq!(s["alerts"][0]["id"], "x");
    assert_eq!(s["error"], "The National Weather Service did not respond. Showing what is available.");
    assert!(build_state(&place(), Some(&only_alerts), None, None, NOW, &Value::Null).is_none(), "alerts alone are not a forecast");

    // Between refreshes only the alerts are asked for, and put into the forecast already shown.
    let quiet = state(Some(&nws(NOW)), Some(&o), NOW);
    let warned = with_alerts(&quiet, &[alert("t", "Tornado Warning", "Extreme", NOW + HOUR)], NOW + 4 * 60_000);
    assert_eq!((warned["alerts"][0]["event"].as_str(), warned["alertsAt"].as_str()), (Some("Tornado Warning"), Some("2026-11-18T20:11:00.000Z")));
    assert_eq!((&warned["hourly"], &warned["updatedAt"]), (&quiet["hourly"], &quiet["updatedAt"]));
    let loading = weathadock_core::weather::empty_state("loading", None, None);
    assert_eq!(with_alerts(&loading, &[], NOW), loading);
}

#[test]
fn what_asks_for_action_now_leads() {
    // As the Weather Service rates them: a Tornado Watch outranks a Severe Thunderstorm Warning.
    let mut all = Vec::new();
    for (event, severity, urgency, onset) in [
        ("Winter Storm Watch", "Severe", "Future", 50), ("Hydrologic Outlook", "Minor", "Future", -1), ("Winter Weather Advisory", "Moderate", "Expected", -1),
        ("High Wind Warning", "Severe", "Expected", 8), ("Flood Watch", "Severe", "Future", -3), ("Tornado Watch", "Extreme", "Future", -2), ("Severe Thunderstorm Warning", "Severe", "Immediate", -1),
    ] {
        let mut a = alert(event, event, severity, NOW + 80 * HOUR);
        a["properties"]["urgency"] = json!(urgency);
        a["properties"]["onset"] = json!(local_iso(NOW + onset * HOUR));
        all.push(a);
    }
    let n = NwsData { alerts: Some(all), ..nws(NOW) };
    let order = |s: &Value| s["alerts"].as_array().unwrap().iter().map(|a| a["event"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let s = state(Some(&n), Some(&open_meteo(NOW)), NOW);
    assert_eq!(order(&s), ["Severe Thunderstorm Warning", "Tornado Watch", "High Wind Warning", "Winter Weather Advisory", "Winter Storm Watch", "Flood Watch", "Hydrologic Outlook"]);
    // The clock alone moves a warning up once it begins.
    let later = advance(&s, NOW + 9 * HOUR).unwrap();
    assert_eq!(order(&later)[..2], ["Severe Thunderstorm Warning", "High Wind Warning"]);
}

#[test]
fn an_alert_is_announced_once_however_often_it_is_reissued() {
    let a = |id: &str, event: &str, severity: &str, replaces: Value| json!({ "id": id, "event": event, "severity": severity, "replaces": replaces });
    let ids = |list: &[Value]| list.iter().map(|a| a["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();

    let first = [a("w1", "Winter Storm Watch", "Moderate", json!([]))];
    let (news, seen) = alerts_to_announce(&first, &[], usize::MAX);
    assert_eq!(ids(&news), ["w1"]);
    assert_eq!(seen, [json!({ "id": "w1", "event": "Winter Storm Watch", "severity": "Moderate" })]);
    assert!(alerts_to_announce(&first, &seen, usize::MAX).0.is_empty(), "the same alert again");

    // Re-issued under a new id with nothing new to say.
    let (news, seen) = alerts_to_announce(&[a("w2", "Winter Storm Watch", "Moderate", json!(["w1"]))], &seen, usize::MAX);
    assert!(news.is_empty());
    assert_eq!(ids(&seen), ["w2", "w1"]);
    // Upgraded to a warning: news. More severe under the same name: news.
    let (news, seen) = alerts_to_announce(&[a("w3", "Winter Storm Warning", "Moderate", json!(["w1", "w2"]))], &seen, usize::MAX);
    assert_eq!(ids(&news), ["w3"]);
    let (news, seen) = alerts_to_announce(&[a("w4", "Winter Storm Warning", "Severe", json!(["w1", "w2", "w3"]))], &seen, usize::MAX);
    assert_eq!(ids(&news), ["w4"]);
    // Downgraded: not worth a notification.
    let (news, seen) = alerts_to_announce(&[a("w5", "Winter Storm Warning", "Moderate", json!(["w4"]))], &seen, usize::MAX);
    assert!(news.is_empty());
    // An unrelated alert is always news, and another place's alerts are not forgotten meanwhile.
    let (news, seen) = alerts_to_announce(&[a("f1", "Flood Warning", "Severe", json!([]))], &seen, usize::MAX);
    assert_eq!(ids(&news), ["f1"]);
    assert!(alerts_to_announce(&[a("w5", "Winter Storm Warning", "Moderate", json!(["w4"]))], &seen, usize::MAX).0.is_empty());

    // Records written by earlier versions were plain ids.
    let old = [json!("w1")];
    assert!(alerts_to_announce(&first, &old, usize::MAX).0.is_empty());
    assert!(alerts_to_announce(&[a("w2", "Winter Storm Watch", "Moderate", json!(["w1"]))], &old, usize::MAX).0.is_empty());
    // The record does not grow for ever.
    let many: Vec<Value> = (0..200).map(|i| json!({ "id": format!("x{i}"), "event": "E", "severity": "Minor" })).collect();
    assert_eq!(alerts_to_announce(&first, &many, usize::MAX).1.len(), 80);
}

#[test]
fn alerts_beyond_the_notification_limit_wait_for_the_next_check() {
    let five: Vec<Value> = (1..=5).map(|i| json!({ "id": format!("a{i}"), "event": format!("Alert {i}"), "severity": "Moderate", "replaces": [] })).collect();
    let ids = |list: &[Value]| list.iter().map(|a| a["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let (news, seen) = alerts_to_announce(&five, &[], 3);
    assert_eq!(ids(&news), ["a1", "a2", "a3"]);
    assert_eq!(ids(&seen), ["a1", "a2", "a3"], "the two not announced are not marked as announced");
    let (news, seen) = alerts_to_announce(&five, &seen, 3);
    assert_eq!(ids(&news), ["a4", "a5"]);
    assert!(alerts_to_announce(&five, &seen, 3).0.is_empty());
}

#[test]
fn a_notification_says_what_and_until_when() {
    let a = json!({ "event": "Winter Storm Warning", "onset": local_iso(NOW - HOUR), "ends": local_iso(hour_start(NOW) + 16 * HOUR), "expires": local_iso(NOW + 2 * HOUR) });
    assert_eq!(alert_notice(&a, "Chicago, IL", NOW, -21600), ("Winter Storm Warning".into(), "Until Thu 6 AM · Chicago, IL".into()));
    let later = json!({ "event": "Wind Advisory", "onset": local_iso(hour_start(NOW) + 4 * HOUR), "ends": local_iso(hour_start(NOW) + 8 * HOUR) });
    assert_eq!(alert_notice(&later, "Chicago, IL", NOW, -21600).1, "From 6 PM until 10 PM · Chicago, IL");
    // No stated end: do not present the message's own expiry as the end of the weather.
    let open = json!({ "event": "Flood Warning", "onset": local_iso(NOW - HOUR), "ends": null, "expires": local_iso(NOW + 2 * HOUR) });
    assert_eq!(alert_notice(&open, "", NOW, -21600), ("Flood Warning".into(), "In effect now".into()));
    assert_eq!(alert_notice(&json!({}), "Chicago, IL", NOW, -21600).0, "Weather Alert");
    let sps = json!({ "event": "Special Weather Statement", "topic": "Patchy dense fog", "ends": local_iso(hour_start(NOW) + 2 * HOUR) });
    assert_eq!(alert_notice(&sps, "Chicago, IL", NOW, -21600).1, "Patchy dense fog · Until 4 PM · Chicago, IL");
    let storm = json!({ "event": "Winter Storm Warning", "topic": "", "amount": "Snow 6–10 in", "ends": local_iso(hour_start(NOW) + 2 * HOUR) });
    assert_eq!(alert_notice(&storm, "Chicago, IL", NOW, -21600).1, "Snow 6–10 in · Until 4 PM · Chicago, IL");
}

#[test]
fn a_statement_says_what_it_is_about() {
    let sps = "Special Weather Statement";
    // The service's own short headline comes first, without the place and the time.
    assert_eq!(alert_topic(sps, "PATCHY DENSE FOG THIS MORNING", ""), "Patchy dense fog");
    assert_eq!(alert_topic(sps, "A STRONG THUNDERSTORM WILL IMPACT PORTIONS OF NORTHWESTERN COOK COUNTY THROUGH 415 PM CDT", ""), "Strong thunderstorm");
    assert_eq!(alert_topic(sps, "Snow squalls possible this afternoon", ""), "Snow squalls possible");
    // Then the headline that opens the text, then its "* WHAT..." line.
    assert_eq!(alert_topic(sps, "", "...AREAS OF BLACK ICE TONIGHT...\n\nTemperatures will fall below freezing."), "Areas of black ice");
    assert_eq!(alert_topic(sps, "", "* WHAT...Gusty winds and low humidity.\n\n* WHERE...Cook County."), "Gusty winds and low humidity");
    // A headline that names no weather falls back to the first hazard the text names.
    assert_eq!(
        alert_topic(sps, "SIGNIFICANT WEATHER ADVISORY FOR COOK COUNTY UNTIL 415 PM CDT", "At 342 PM CDT, Doppler radar was tracking a strong thunderstorm near Elgin. Half inch hail is possible."),
        "Strong thunderstorms"
    );
    assert_eq!(alert_topic(sps, "Special Weather Statement issued December 2 at 9:10AM CST", "Light freezing drizzle may glaze untreated roads."), "Freezing drizzle");
    // Warnings and advisories already say what they are; so does a statement with nothing usable.
    assert_eq!(alert_topic("Winter Storm Warning", "HEAVY SNOW TONIGHT", "* WHAT...Heavy snow."), "");
    assert_eq!(alert_topic(sps, "", "The National Weather Service will update this statement."), "");
    assert_eq!(alert_topic("Hazardous Weather Outlook", "", "This hazardous weather outlook is for Cook County.\n\nWind chills as low as 20 below zero tonight."), "Wind chills");
    // A headline too long to show names its hazard instead of being cut short.
    assert_eq!(alert_topic(sps, "SCATTERED SHOWERS AND EMBEDDED THUNDERSTORMS WITH SMALL HAIL AND GUSTY WINDS", ""), "Thunderstorms");
}

// ---------------------------------------------------------------- measured where a station is near

/// The Weather Service's list of the stations around downtown Chicago, as the Windows test run
/// fetched it on 24 November 2026. The first entry is the service's own, in full. The next 29
/// are cut down to what the run printed of each: identifier, position and height.
fn station_list() -> Value {
    serde_json::from_str(include_str!("fixtures/stations-chicago.json")).unwrap()
}

/// Midway airport's report of 15:35 UTC that day, as the service sent it: 2°C with a dew point
/// of -4°C, wind from 350° at 12.96 km/h without gusts, 103,555.77 Pa, ten miles of visibility.
fn captured() -> Value {
    serde_json::from_str(include_str!("fixtures/station-report-kmdw.json")).unwrap()
}

fn midway() -> Station {
    nearby_stations(&station_list(), 41.8858, -87.6181).remove(0)
}

fn value(unit: &str, value: Value, checked: &str) -> Value {
    json!({ "unitCode": format!("wmoUnit:{unit}"), "value": value, "qualityControl": checked })
}

/// That report, as if it had been taken at another moment.
fn report(taken: i64) -> Value {
    let mut r = captured();
    r["properties"]["timestamp"] = json!(chrono::DateTime::from_timestamp_millis(taken).unwrap().format("%Y-%m-%dT%H:%M:%S+00:00").to_string());
    r
}

/// The state with the given report, taken 14 minutes ago, laid over the usual two answers.
fn measured(report: &Value) -> Value {
    let reading = read_station(report, &midway(), NOW).expect("a usable report");
    build_state(&place(), Some(&nws(NOW)), Some(&open_meteo(NOW)), Some(&reading), NOW, &Value::Null).unwrap()
}

#[test]
fn now_is_measured_where_an_official_station_is_near() {
    // Of the thirty stations nearest to downtown Chicago one is within reach: Midway airport,
    // 16 km away. O'Hare, 26 km away, is not, and neither would a volunteer's station next door be.
    let mut list = station_list();
    assert_eq!(list["features"].as_array().unwrap().len(), 30);
    list["features"].as_array_mut().unwrap().insert(0, json!({ "type": "Feature", "geometry": { "type": "Point", "coordinates": [-87.62, 41.89] },
        "properties": { "stationIdentifier": "E1234", "name": "EW1234 Chicago", "elevation": { "unitCode": "wmoUnit:m", "value": 182 } } }));
    let near = nearby_stations(&list, 41.8858, -87.6181);
    assert_eq!(near.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["KMDW"]);
    assert_eq!((near[0].name.as_str(), near[0].km.round(), near[0].elevation), ("Chicago Midway Airport", 16.0, Some(188.0616)));
    // The city is said once ("Chicago, Chicago Midway Airport" in the list); a name that is
    // not that pattern stays whole.
    let named = |name: &str| {
        let one = json!({ "features": [{ "geometry": { "coordinates": [-87.62, 41.89] }, "properties": { "stationIdentifier": "KXYZ", "name": name } }] });
        nearby_stations(&one, 41.8858, -87.6181)[0].name.clone()
    };
    assert_eq!(named("Denver, Centennial Airport"), "Denver, Centennial Airport");
    assert_eq!(named("Chicago, Chicago-O'Hare International Airport"), "Chicago-O'Hare International Airport");
    assert_eq!(named("Chicago, Chicago"), "Chicago, Chicago");

    // The report, read twenty minutes after it was taken as on that run, whose own trace said:
    // "35.6°F, dew point 24.8°F, wind 8.1 mph from 350°, 30.58 inHg, 10.00 mi".
    let taken = chrono::DateTime::parse_from_rfc3339("2026-11-24T15:35:00+00:00").unwrap().timestamp_millis();
    let reading = read_station(&captured(), &near[0], taken + 20 * 60_000).unwrap();
    let to = |places: i32, v: f64| (v * 10f64.powi(places)).round() / 10f64.powi(places);
    let wind = reading.wind.as_ref().unwrap();
    assert_eq!((reading.at, to(1, reading.temp), reading.dew.map(|d| to(1, d))), (taken, 35.6, Some(24.8)));
    assert_eq!((to(1, wind.speed), wind.from, wind.gust), (8.1, Some(350.0), None));
    assert_eq!((reading.pressure.map(|p| to(2, p)), reading.visibility.map(|v| to(2, v))), (Some(30.58), Some(10.0)));

    // On screen, with the same report taken 14 minutes ago.
    let s = measured(&report(NOW - 14 * 60_000));
    let c = &s["current"];
    assert_eq!((c["temp"].as_i64(), c["dewPoint"].as_i64(), c["humidity"].as_i64()), (Some(36), Some(25), Some(64)));
    assert_eq!((c["windSpeed"].as_i64(), c["windDir"].as_str(), c["windGust"].is_null()), (Some(8), Some("N"), true));
    assert_eq!((c["pressure"].as_f64(), c["visibility"].as_f64()), (Some(30.58), Some(10.0)));
    assert_eq!(c["feelsLike"], 29, "wind chill from the measured temperature and the measured wind");
    assert_eq!(c["feelsLike"], feels_like(35.6, Some(12.96 / 1.609344), Some(64.0)).round() as i64);
    // What this app works out from the report agrees with the service's own figures for it.
    let theirs = |key: &str| captured()["properties"][key]["value"].as_f64().unwrap();
    assert_eq!(c["humidity"], theirs("relativeHumidity").round() as i64);
    assert_eq!(c["feelsLike"], (theirs("windChill") * 1.8 + 32.0).round() as i64);
    assert_eq!((c["observedAt"].as_str(), c["station"]["id"].as_str(), c["station"]["name"].as_str()), (Some("2026-11-18T19:53:00.000Z"), Some("KMDW"), Some("Chicago Midway Airport")));
    assert_eq!(c["station"]["miles"], 10.0);

    // Everything else on screen follows the measured temperature.
    assert_now_row_matches(&s);
    assert_eq!((s["today"]["high"].as_i64(), s["today"]["low"].as_i64()), (Some(57), Some(36)), "the day's range contains what is measured now");
    assert_eq!(advance(&s, NOW), None);
    assert_eq!(s["sources"], json!({ "nws": true, "nwsDaily": true, "openMeteo": true, "alerts": true }));
}

#[test]
fn the_sky_words_stay_with_the_source_that_times_the_rain() {
    // Say the station called it "Light Rain" 14 minutes ago while the 15-minute steps say it is
    // dry. Only one of the two is shown, so the words can never argue with the rain heads-up beside them.
    let mut r = report(NOW - 14 * 60_000);
    r["properties"]["textDescription"] = json!("Light Rain");
    let (modelled, s) = (state(Some(&nws(NOW)), Some(&open_meteo(NOW)), NOW), measured(&r));
    for key in ["condition", "icon", "isDay", "uvIndex"] {
        assert_eq!(s["current"][key], modelled["current"][key], "{key}");
    }
    for key in ["nextPrecip", "minutely", "alerts", "location", "nwsHigh"] {
        assert_eq!(s[key], modelled[key], "{key}");
    }
    assert_eq!(s["hourly"][1], modelled["hourly"][1], "the hours ahead are the forecast's, as before");
    assert!(modelled["current"]["observedAt"].is_null() && modelled["current"]["station"].is_null(), "nothing is called measured without a station");
}

#[test]
fn a_report_stands_for_now_only_while_it_is_fresh() {
    let station = midway();
    // Most stations report once an hour: one report stays until the next has had half an hour to arrive.
    assert!(read_station(&report(NOW - 90 * 60_000), &station, NOW).is_ok());
    assert_eq!(read_station(&report(NOW - 91 * 60_000), &station, NOW).unwrap_err(), "its report is 91 minutes old");
    assert!(read_station(&report(NOW - 400 * 24 * HOUR), &station, NOW).is_err());
    // A PC whose clock runs a few minutes behind is fine; a report from tomorrow is not.
    assert_eq!(read_station(&report(NOW + 3 * 60_000), &station, NOW).unwrap().at, NOW);
    assert!(read_station(&report(NOW + 11 * 60_000), &station, NOW).is_err());
    // More than an hour old is late: another station is asked, and the newer report wins. Of two
    // taken together the first one asked, the nearer station's, stays.
    let taken = |minutes: i64| read_station(&report(NOW - minutes * 60_000), &station, NOW).unwrap();
    assert!(taken(60).recent(NOW) && !taken(61).recent(NOW));
    assert_eq!(Reading::newer(None, taken(82)), taken(82));
    assert_eq!(Reading::newer(Some(taken(82)), taken(70)), taken(70));
    assert_eq!(Reading::newer(Some(taken(70)), taken(82)), taken(70));
    let mut farther = taken(70);
    farther.station.km += 5.0;
    assert_eq!(Reading::newer(Some(taken(70)), farther), taken(70));

    let mut undated = report(NOW);
    undated["properties"]["timestamp"] = json!(null);
    assert!(read_station(&undated, &station, NOW).is_err());

    // Ninety minutes without news and the forecast for the hour takes over, as it always has.
    // From then on nothing on screen is called measured.
    let s = measured(&report(NOW - 14 * 60_000));
    let later = advance(&s, NOW + 40 * 60_000).unwrap();
    assert_eq!((later["current"]["temp"].as_i64(), later["current"]["observedAt"].as_str()), (Some(36), Some("2026-11-18T19:53:00.000Z")));
    let later = advance(&s, NOW + 91 * 60_000).unwrap();
    assert_eq!(later["current"]["temp"], 54);
    assert!(later["current"]["observedAt"].is_null() && later["current"]["station"].is_null() && later["current"]["pressure"].is_null());
    assert_now_row_matches(&later);
}

#[test]
fn a_value_the_service_turned_down_is_not_shown() {
    let station = midway();
    // X: failed the service's quality control. Q: questioned. B: marked bad by a person.
    for flag in ["X", "Q", "B"] {
        let mut r = report(NOW);
        r["properties"]["temperature"]["qualityControl"] = json!(flag);
        assert_eq!(read_station(&r, &station, NOW).unwrap_err(), "its report has no temperature", "{flag}");
        let mut r = report(NOW);
        for key in ["dewpoint", "windSpeed", "barometricPressure", "visibility"] {
            r["properties"][key]["qualityControl"] = json!(flag);
        }
        let reading = read_station(&r, &station, NOW).unwrap();
        assert!(reading.dew.is_none() && reading.wind.is_none() && reading.pressure.is_none() && reading.visibility.is_none(), "{flag}");
    }
    // Verified, screened, passed a coarse check, or not checked yet: taken, within what is physically possible.
    for flag in ["V", "S", "C", "G", "Z"] {
        let mut r = report(NOW);
        r["properties"]["temperature"]["qualityControl"] = json!(flag);
        assert!(read_station(&r, &station, NOW).is_ok(), "{flag}");
    }
    for (key, absurd) in [("temperature", 99.0), ("windSpeed", 900.0), ("windSpeed", -4.0), ("barometricPressure", 10_166.0), ("visibility", -1.0), ("windDirection", 720.0)] {
        let mut r = report(NOW);
        r["properties"][key]["value"] = json!(absurd);
        match read_station(&r, &station, NOW) {
            Err(why) => assert_eq!((key, why.as_str()), ("temperature", "its report has no temperature")),
            Ok(reading) => assert!(
                match key {
                    "windSpeed" => reading.wind.is_none(),
                    "windDirection" => reading.wind.unwrap().from.is_none(),
                    "barometricPressure" => reading.pressure.is_none(),
                    _ => reading.visibility.is_none(),
                },
                "{key} {absurd}"
            ),
        }
    }
}

#[test]
fn a_unit_this_app_does_not_know_is_never_guessed() {
    let station = midway();
    // The service used to send the wind in metres per second: 3.6 m/s is 8 mph too.
    let mut r = report(NOW);
    r["properties"]["windSpeed"] = json!({ "unitCode": "unit:m_s-1", "value": 3.6, "qualityControl": "V" });
    assert_eq!(read_station(&r, &station, NOW).unwrap().wind.unwrap().speed.round(), 8.0);
    r["properties"]["windSpeed"] = value("kn", json!(9), "V");
    r["properties"]["barometricPressure"] = value("hPa", json!(1016.6), "V");
    r["properties"]["visibility"] = value("km", json!(16), "V");
    r["properties"]["dewpoint"] = value("K", json!(274.2), "V");
    let reading = read_station(&r, &station, NOW).unwrap();
    assert!(reading.wind.is_none() && reading.pressure.is_none() && reading.visibility.is_none() && reading.dew.is_none());
    r["properties"]["temperature"] = value("K", json!(277.0), "V");
    assert!(read_station(&r, &station, NOW).is_err());
    r["properties"]["temperature"] = value("degF", json!(39.0), "V");
    assert_eq!(read_station(&r, &station, NOW).unwrap().temp, 39.0);
}

#[test]
fn what_a_station_leaves_out_stays_in_step_with_what_it_reports() {
    // No dew point from the station: the model's stays (31°F), and the humidity is the one
    // that follows from the measured temperature and that dew point, not the model's 40%.
    let mut r = report(NOW - 14 * 60_000);
    r["properties"]["dewpoint"]["value"] = json!(null);
    let c = measured(&r)["current"].clone();
    assert_eq!((c["temp"].as_i64(), c["dewPoint"].as_i64(), c["humidity"].as_i64()), (Some(36), Some(31), Some(83)));
    // A modelled dew point above the measured temperature would be fog that is not there.
    let mut o = open_meteo(NOW);
    o["hourly"]["dew_point_2m"] = json!(vec![45.0; 72]);
    let reading = read_station(&r, &midway(), NOW).unwrap();
    let c = build_state(&place(), Some(&nws(NOW)), Some(&o), Some(&reading), NOW, &Value::Null).unwrap()["current"].clone();
    assert_eq!((c["dewPoint"].as_i64(), c["humidity"].as_i64()), (Some(36), Some(100)));
    // The same when the station itself reports a dew point a hair above its temperature.
    let mut r = report(NOW - 14 * 60_000);
    r["properties"]["dewpoint"]["value"] = json!(2.1);
    let c = measured(&r)["current"].clone();
    assert_eq!((c["temp"].as_i64(), c["dewPoint"].as_i64(), c["humidity"].as_i64()), (Some(36), Some(36), Some(100)));

    // No wind from the station: the model's wind stays as one set (speed, direction and gusts),
    // and the wind chill is worked out from the measured temperature and that wind.
    let mut r = report(NOW - 14 * 60_000);
    r["properties"]["windSpeed"]["value"] = json!(null);
    let c = measured(&r)["current"].clone();
    assert_eq!((c["windSpeed"].as_i64(), c["windDir"].as_str(), c["windGust"].as_i64()), (Some(6), Some("W"), Some(12)));
    assert_eq!(c["feelsLike"], feels_like(35.6, Some(6.0), None).round() as i64);
    // Calm air comes from nowhere and chills nothing.
    let mut r = report(NOW - 14 * 60_000);
    r["properties"]["windSpeed"]["value"] = json!(0);
    r["properties"]["windDirection"]["value"] = json!(0);
    let c = measured(&r)["current"].clone();
    assert_eq!((c["windSpeed"].as_i64(), c["windDir"].is_null(), c["windGust"].is_null(), c["feelsLike"].as_i64()), (Some(0), true, true, Some(36)));
    // Gusts are reported only when there are any.
    let mut r = report(NOW - 14 * 60_000);
    r["properties"]["windGust"] = value("km_h-1", json!(40.7), "V");
    assert_eq!(measured(&r)["current"]["windGust"], 25);

    // No pressure or visibility from the station: the model's stay.
    let mut r = report(NOW - 14 * 60_000);
    r["properties"]["barometricPressure"]["value"] = json!(null);
    r["properties"]["visibility"]["value"] = json!(null);
    let c = measured(&r)["current"].clone();
    assert_eq!((c["pressure"].as_f64(), c["visibility"].as_f64()), (Some(30.0), Some(10.0)));
    // Fog at the station: a quarter of a mile is shown as a quarter of a mile, not as 0.3.
    for (metres, miles) in [(402.336, 0.25), (2816.352, 1.75), (4828.032, 3.0), (16093.44, 10.0), (24140.16, 15.0)] {
        let mut r = report(NOW - 14 * 60_000);
        r["properties"]["visibility"]["value"] = json!(metres);
        assert_eq!(measured(&r)["current"]["visibility"], miles);
    }

    // Without Open-Meteo the station is laid over the forecast for the hour instead.
    let reading = read_station(&report(NOW - 14 * 60_000), &midway(), NOW).unwrap();
    let s = build_state(&place(), Some(&nws(NOW)), None, Some(&reading), NOW, &Value::Null).unwrap();
    assert_eq!((s["current"]["temp"].as_i64(), s["current"]["condition"].as_str(), s["current"]["uvIndex"].is_null()), (Some(36), Some("Sunny"), true));
    assert_now_row_matches(&s);
}

#[test]
fn a_station_up_the_mountain_does_not_speak_for_the_valley() {
    let station = |metres: Option<f64>| Station { id: "KXYZ".into(), name: "Pass".into(), km: 9.0, elevation: metres };
    // Air cools about 2°F for every 150 m of height.
    assert!(station(Some(1740.0)).level_with(Some(1650.0)));
    assert!(!station(Some(2400.0)).level_with(Some(1650.0)));
    assert!(!station(Some(1650.0)).level_with(Some(1801.0)));
    assert!(station(None).level_with(Some(1650.0)) && station(Some(1650.0)).level_with(None), "unknown heights rule nothing out");
    // Open-Meteo says how high the exact spot lies; the Weather Service knows its grid square.
    assert_eq!(ground_elevation(Some(&nws(NOW)), Some(&json!({ "elevation": 179.0 }))), Some(179.0));
    assert_eq!(ground_elevation(Some(&nws(NOW)), Some(&json!({}))), Some(181.0));
    assert_eq!(ground_elevation(None, None), None);
    // A height given in feet is not read as metres.
    let mut list = station_list();
    list["features"][0]["properties"]["elevation"] = json!({ "unitCode": "wmoUnit:ft", "value": 617 });
    assert_eq!(nearby_stations(&list, 41.8858, -87.6181)[0].elevation, None);
}

// ---------------------------------------------------------------- whatever the services send

#[test]
fn nothing_the_services_send_can_crash_the_merge() {
    let junk = [
        json!(null), json!("x"), json!(1e300), json!(-1e300), json!(f64::MAX), json!(i64::MAX), json!(i64::MIN), json!(-1), json!(0),
        json!([]), json!({}), json!([null, "é", 9e18]), json!("2026-11-18"), json!("日本語日本語日本語日本語"), json!("9999-99-99T99:99:99Z"), json!(true),
    ];
    let good = (nws(NOW), open_meteo(NOW));
    let mut built = 0;
    for j in &junk {
        // Every field of every Open-Meteo block replaced in turn, then every block itself.
        for block in ["current", "minutely_15", "hourly", "daily"] {
            let keys: Vec<String> = good.1[block].as_object().unwrap().keys().cloned().collect();
            for key in keys {
                let mut o = good.1.clone();
                o[block][key.as_str()] = if o[block][key.as_str()].is_array() && !j.is_array() { json!(vec![j.clone(); 72]) } else { j.clone() };
                let s = build_state(&place(), Some(&good.0), Some(&o), None, NOW, j);
                built += usize::from(s.as_ref().map_or(false, |s| advance(s, NOW + 5 * HOUR).is_some()));
                let _ = build_state(&place(), None, Some(&o), None, NOW, &Value::Null).map(|s| advance(&s, NOW + 30 * HOUR));
            }
            let mut o = good.1.clone();
            o[block] = j.clone();
            let _ = build_state(&place(), None, Some(&o), None, NOW, &Value::Null).map(|s| advance(&s, NOW + HOUR));
        }
        let mut o = good.1.clone();
        o["utc_offset_seconds"] = j.clone();
        let _ = build_state(&place(), Some(&good.0), Some(&o), None, NOW, &Value::Null);
        // Every field of the Weather Service periods, hours and alerts.
        for key in ["startTime", "endTime", "isDaytime", "temperature", "probabilityOfPrecipitation", "shortForecast", "detailedForecast", "windSpeed", "relativeHumidity"] {
            let mut n = good.0.clone();
            for p in n.daily.iter_mut().chain(n.hourly.iter_mut()) {
                p[key] = j.clone();
            }
            n.alerts = Some(vec![j.clone(), json!({ "properties": j }), json!({ "properties": { "status": "Actual", "id": j, "event": j, "ends": j, "onset": j, "references": j, "severity": j } })]);
            for om in [Some(&good.1), None] {
                if let Some(s) = build_state(&place(), Some(&n), om, None, NOW, &Value::Null) {
                    let _ = advance(&s, NOW + 7 * HOUR);
                    let list = s["alerts"].as_array().unwrap();
                    let _ = alerts_to_announce(list, &junk, usize::MAX);
                    for a in list {
                        let _ = alert_notice(a, "Chicago, IL", NOW, -21600);
                    }
                }
            }
        }
        let _ = (alert_notice(j, "", NOW, i32::MAX), alerts_to_announce(&junk, &junk, usize::MAX), advance(j, NOW), icon_from_text(j.as_str().unwrap_or("")));
        // The station list and the station's report, whole and field by field.
        let station = midway();
        let lists = [j.clone(), json!({ "features": j }), json!({ "features": [j, { "properties": j, "geometry": j },
            { "properties": { "stationIdentifier": "KMDW", "name": j, "elevation": j }, "geometry": { "coordinates": [j, j] } },
            { "properties": { "stationIdentifier": j, "name": "x", "elevation": { "unitCode": j, "value": j } }, "geometry": { "coordinates": j } }] })];
        for list in &lists {
            for (lat, lon) in [(41.8858, -87.6181), (f64::MAX, f64::MIN), (0.0, 0.0)] {
                assert!(nearby_stations(list, lat, lon).len() <= 1);
            }
        }
        let _ = (read_station(j, &station, NOW), read_station(&json!({ "properties": j }), &station, NOW), ground_elevation(None, Some(j)));
        for key in ["timestamp", "temperature", "dewpoint", "windDirection", "windSpeed", "windGust", "barometricPressure", "visibility"] {
            for damaged in [j.clone(), json!({ "unitCode": j, "value": 3.9, "qualityControl": "V" }), json!({ "unitCode": "wmoUnit:degC", "value": j, "qualityControl": j })] {
                let mut r = report(NOW - 14 * 60_000);
                r["properties"][key] = damaged;
                for now in [NOW, i64::MAX, i64::MIN, 0] {
                    if let Ok(reading) = read_station(&r, &station, now) {
                        let s = build_state(&place(), Some(&good.0), Some(&good.1), Some(&reading), NOW, &Value::Null).unwrap();
                        assert_now_row_matches(&s);
                        let _ = advance(&s, NOW + 2 * HOUR);
                    }
                }
            }
        }
        for now in [0, -1, 4_102_444_800_000, -62_000_000_000_000] {
            let _ = build_state(&place(), Some(&good.0), Some(&good.1), None, now, j).map(|s| advance(&s, now));
            let _ = advance(&state(Some(&good.0), Some(&good.1), NOW), now);
        }
    }
    assert!(built > 100, "most damaged answers still produce a forecast ({built})");
}

#[test]
fn an_alert_says_how_much_will_fall() {
    // Winter products: the "* WHAT..." line states the total.
    assert_eq!(alert_amount("* WHAT...Heavy snow expected. Total snow accumulations of 6 to 10 inches. Winds gusting as high as 35 mph.\n\n* WHERE...Cook County."), "Snow 6–10 in");
    assert_eq!(alert_amount("* WHAT...Snow. Additional snow accumulations between 2 and 4 inches."), "Snow 2–4 in");
    assert_eq!(alert_amount("* WHAT...Lake effect snow. Total snow accumulations of 1 to 2 feet, with localized amounts up to 30 inches."), "Snow 1–2 ft");
    assert_eq!(alert_amount("* WHAT...Mixed precipitation. Total snow and sleet accumulations of 2 to 4 inches and ice accumulations of around one tenth of an inch."), "Snow 2–4 in · ice 0.1 in");
    assert_eq!(alert_amount("* WHAT...Freezing rain. Total ice accumulations of a quarter of an inch."), "Ice ¼ in");
    assert_eq!(alert_amount("* WHAT...Freezing drizzle. Ice accumulations of a light glaze."), "Ice glaze");
    assert_eq!(alert_amount("* WHAT...Snow. Total snow accumulations up to one inch."), "Snow up to 1 in");
    assert_eq!(alert_amount("* WHAT...Snow. Total snow accumulations of a trace to 2 inches."), "Snow up to 2 in");
    assert_eq!(alert_amount("* WHAT...Snow. Total snow accumulations of 8 inches to a foot."), "Snow 8–12 in");
    assert_eq!(alert_amount("* WHAT...Snow. Total snow accumulations of 2-4 inches."), "Snow 2–4 in");
    // Flood products and statements.
    assert_eq!(alert_amount("* WHAT...Flooding caused by excessive rainfall is possible.\n\n* ADDITIONAL DETAILS...\n  - Rainfall totals of 2 to 4 inches with locally higher amounts are expected."), "Rain 2–4 in");
    assert_eq!(alert_amount("Snow showers will move through this evening. Up to an inch of snow is possible, which may make roads slick."), "Snow up to 1 in");
    assert_eq!(alert_amount("Rainfall amounts between a half and three quarters of an inch."), "Rain ½–¾ in");
    assert_eq!(alert_amount("Heavy rain could bring 1 to 2 inches of rain to the area tonight."), "Rain 1–2 in");
    // What has already fallen, or how fast it falls, is not a forecast total.
    assert_eq!(alert_amount("Between 2 and 3 inches of rain have already fallen. Additional rainfall is possible."), "");
    assert_eq!(alert_amount("Snowfall rates of 1 to 2 inches per hour are possible."), "");
    assert_eq!(alert_amount("Rain could fall at 1 inch of rain per hour."), "");
    assert_eq!(alert_amount("* WHAT...Southwest winds 25 to 35 mph with gusts up to 50 mph."), "");
    assert_eq!(alert_amount("* WHAT...Dense fog with visibility one quarter mile or less."), "");
    assert_eq!(alert_amount(""), "");
}

/// A notice names times in the offset in force then, across a daylight-saving change.
#[test]
fn alert_notice_across_daylight_saving() {
    // Announced Sat 31 Oct 2026, 10 PM CDT (03:00 UTC); ends Sun 1 Nov, 6 AM CST (12:00 UTC).
    let now = 1_793_502_000_000; // 2026-11-01T03:00:00Z
    let a = json!({ "id": "a", "event": "Winter Storm Warning", "ends": "2026-11-01T06:00:00-06:00" });
    assert_eq!(alert_notice_in(&a, "Chicago, IL", now, -18000, "America/Chicago").1, "Until Sun 6 AM · Chicago, IL");
    // Without a zone the old behaviour stays (one offset for everything).
    assert_eq!(alert_notice(&a, "Chicago, IL", now, -18000).1, "Until Sun 7 AM · Chicago, IL");
    // Spring forward: announced Sat 13 Mar 2027 9 PM CST, ends Sun 14 Mar 9 AM CDT (14:00 UTC).
    let now = 1_804_993_200_000; // 2027-03-14T03:00:00Z
    let b = json!({ "id": "b", "event": "Flood Warning", "ends": "2027-03-14T09:00:00-05:00" });
    assert_eq!(alert_notice_in(&b, "", now, -21600, "America/Chicago").1, "Until Sun 9 AM");
    // Arizona keeps one offset.
    assert_eq!(offset_at("America/Phoenix", -25200, now, now + 200 * 86_400_000), -25200);
    // Same side of the change: unchanged; far side: one hour more or less.
    assert_eq!(offset_at("America/New_York", -14400, 1_793_502_000_000, 1_793_502_000_000 + 3_600_000), -14400);
    assert_eq!(offset_at("America/New_York", -14400, 1_793_502_000_000, 1_793_502_000_000 + 10 * 86_400_000), -18000);
    assert_eq!(offset_at("", -14400, 1_793_502_000_000, 1_793_502_000_000 + 10 * 86_400_000), -14400);
}

#[test]
fn zip_from_the_geocoder() {
    let body = json!({ "results": [
        { "name": "Elsewhere", "country_code": "CA", "postcodes": ["62701"], "latitude": 1.0, "longitude": 2.0, "admin1": "Ontario" },
        { "name": "Springfield", "country_code": "US", "postcodes": ["62701", "62702"], "latitude": 39.80172, "longitude": -89.64371, "admin1": "Illinois" },
    ] });
    assert_eq!(place_from_geocoder("62701", &body), Some(json!({ "zip": "62701", "city": "Springfield", "state": "IL", "lat": 39.8017, "lon": -89.6437 })));
    assert_eq!(place_from_geocoder("99999", &body), None);
    assert_eq!(state_abbreviation("Puerto Rico"), Some("PR"));
}

// ---------------------------------------------------------------- days 8 to 14

#[test]
fn the_second_week_is_kept_apart_as_a_rough_guide() {
    let (n, mut o) = (nws(NOW), open_meteo(NOW));
    let first = o["daily"]["time"][0].as_i64().unwrap();
    o["daily"] = json!({ "time": (0..15).map(|i| first + i * 86_400).collect::<Vec<_>>(), "weather_code": vec![61; 15],
        "temperature_2m_max": (0..15).map(|i| 50.4 + i as f64).collect::<Vec<_>>(), "temperature_2m_min": vec![39.0; 15], "precipitation_probability_max": vec![35; 15] });
    o["daily"]["temperature_2m_max"][12] = Value::Null;
    let s = state(Some(&n), Some(&o), NOW);
    let days = |list: &Value| list.as_array().unwrap().iter().map(|d| d["date"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(days(&s["daily"]), (18..25).map(|d| format!("2026-11-{d}")).collect::<Vec<_>>(), "the week stays the Weather Service's");
    assert_eq!(days(&s["outlook"]), ["2026-11-25", "2026-11-26", "2026-11-27", "2026-11-28", "2026-11-29", "2026-12-01"], "a day without figures is left out");
    assert_eq!(s["outlook"][0], json!({ "date": "2026-11-25", "name": "Wed", "high": 57, "low": 39, "icon": "rain", "condition": "Rain possible", "precipProb": 35.0 }));
    assert_eq!(state(Some(&n), None, NOW)["outlook"], json!([]));
    // Nothing is counted twice and no day is lost when midnight passes without fresh data.
    let later = advance(&s, NOW + 11 * HOUR).unwrap();
    assert_eq!([days(&later["daily"]), days(&later["outlook"])].concat(), [days(&s["daily"])[1..].to_vec(), days(&s["outlook"])].concat());
}

#[test]
fn fifteen_days_are_asked_for_but_only_the_hours_in_use() {
    let url = weathadock_core::weather::open_meteo_url(41.9, -87.6);
    assert!(url.contains("&forecast_days=15&forecast_hours=72&"), "{url}");
}

#[test]
fn the_second_week_shows_how_far_the_runs_spread() {
    let mut s = state(Some(&nws(NOW)), Some(&open_meteo(NOW)), NOW);
    s["outlook"] = json!([{ "date": "2026-11-26", "high": 60, "low": 40 }, { "date": "2026-12-01", "high": 61, "low": 41 }]);
    let day = NOW / 86_400_000 * 86_400 + 6 * 3600; // midnight in Chicago
    let mut daily = json!({ "time": (0..15).map(|i| day + i * 86_400).collect::<Vec<_>>() });
    for run in 0..51 {
        let name = |v: &str| if run == 0 { v.to_string() } else { format!("{v}_member{run:02}") };
        daily[name("temperature_2m_max")] = json!(vec![30.0 + run as f64; 15]);
        daily[name("temperature_2m_min")] = json!(vec![Some(10.0 + run as f64); 9]); // the last days are missing
    }
    let spread = read_spread(&json!({ "utc_offset_seconds": -21600, "daily": daily }), NOW).unwrap();
    let t = with_spread(&s, &spread, NOW);
    assert_eq!(t["outlook"][0], json!({ "date": "2026-11-26", "high": 55, "low": 35, "highRange": [35, 75], "lowRange": [15, 55] }));
    assert_eq!(t["outlook"][1], s["outlook"][1], "a day the ensemble does not reach stays as it is");
    assert!(!spread_due(&t, NOW + 5 * HOUR) && spread_due(&t, NOW + 6 * HOUR) && spread_due(&s, NOW));
    assert_eq!(with_spread(&s, &spread, NOW + 40 * HOUR), s, "an old spread is not shown");
    assert_eq!(read_spread(&json!({ "daily": { "time": [day], "temperature_2m_max": [50.0], "temperature_2m_min": [30.0] } }), NOW), None, "one run is no spread");
    assert_eq!(read_spread(&json!({ "error": true }), NOW), None);
}

// ---------------------------------------------------------------- notices

#[test]
fn warnings_only_and_quiet_hours() {
    let a = |id: &str, event: &str| json!({ "id": id, "event": event, "severity": "Severe", "replaces": [] });
    let all = [a("1", "Tornado Warning"), a("2", "Wind Advisory"), a("3", "Winter Storm Watch")];
    let ids = |l: &[Value]| l.iter().map(|a| a["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    // Warnings only: the rest counts as seen, so switching back does not bring a burst.
    let (news, seen) = alerts_to_tell(&all, &[], 3, true, false);
    assert_eq!((ids(&news), seen.len()), (vec!["1".to_string()], 3));
    // At night the warning comes through, the others in the morning.
    let (news, seen) = alerts_to_tell(&all, &[], 3, false, true);
    assert_eq!((ids(&news), seen.len()), (vec!["1".to_string()], 1));
    assert_eq!(ids(&alerts_to_tell(&all, &seen, 3, false, false).0), ["2", "3"]);
}

#[test]
fn rain_is_announced_just_before_it_starts() {
    let s = |start: i64, certainty: &str| json!({ "updatedAt": local_iso(NOW - 5 * MIN), "utcOffset": -21600, "nextPrecip": {
        "kind": "rain", "certainty": certainty, "startsAt": local_iso(start), "endsAt": local_iso(start + 2 * HOUR) } });
    let (title, text) = rain_notice(&s(NOW + 15 * MIN, "timed"), "Springfield, IL", NOW).unwrap();
    assert_eq!(title, "Rain in 15 min");
    assert!(text.starts_with("Around ") && text.contains(", until about ") && text.ends_with(" · Springfield, IL"), "{text}");
    for (start, certainty) in [(NOW + 20 * MIN, "timed"), (NOW, "timed"), (NOW + 15 * MIN, "possible"), (NOW + 15 * MIN, "likely")] {
        assert_eq!(rain_notice(&s(start, certainty), "", NOW), None);
    }
    assert_eq!(rain_notice(&s(NOW + 65 * MIN, "timed"), "", NOW + 50 * MIN), None, "from an old forecast");
    assert_eq!(rain_notice(&json!({}), "", NOW), None);
}

// ---------------------------------------------------------------- words

#[test]
fn amounts_for_a_day() {
    let n = |day: &str, night: &str| {
        let mut n = nws(NOW);
        n.daily[2]["detailedForecast"] = json!(day);
        n.daily[3]["detailedForecast"] = json!(night);
        state(Some(&n), None, NOW)["daily"][1]["amount"].as_str().unwrap().to_string()
    };
    assert_eq!(n("Snow. New snow accumulation of 1 to 3 inches possible.", "Snow. New snow accumulation of 2 to 4 inches possible."), "Snow 3–7 in");
    assert_eq!(n("Sunny.", "Snow. New snow accumulation of around one inch possible."), "Snow 1 in");
    assert_eq!(n("Rain. New rainfall amounts between a quarter and half of an inch possible.", ""), "Rain ¼–½ in");
    assert_eq!(n("Rain. New rainfall amounts of less than a tenth of an inch possible.", "New snow accumulation of less than a half inch possible."), "Snow up to ½ in");
    assert_eq!(n("Rain. New rainfall amounts between a tenth and quarter of an inch possible.", "Rain. New rainfall amounts between a tenth and quarter of an inch possible."), "Rain 0.2–½ in");
    assert_eq!(n("Mostly sunny, with a high near 41.", "Rain. New rainfall amounts of less than a tenth of an inch possible."), "");
}

#[test]
fn an_alert_reads_in_parts() {
    let parts = |text: &str| {
        let f = json!({ "properties": { "id": "a", "status": "Actual", "messageType": "Alert", "event": "Winter Storm Warning", "severity": "Severe", "ends": local_iso(NOW + HOUR), "description": text } });
        state(Some(&NwsData { alerts: Some(vec![f]), ..nws(NOW) }), None, NOW)["alerts"][0]["parts"].clone()
    };
    assert_eq!(parts("* WHAT...Heavy snow. Total snow accumulations between 4 and\n8 inches.\n\n* WHERE...Portions of central Illinois.\n\n* ADDITIONAL DETAILS...Roads\nwill be slippery.\n- Snow at 2 PM.\n- Wind\nlater."),
        json!([{ "title": "What", "lines": ["Heavy snow. Total snow accumulations between 4 and 8 inches."] }, { "title": "Where", "lines": ["Portions of central Illinois."] },
            { "title": "Additional details", "lines": ["Roads will be slippery.", "Snow at 2 PM.", "Wind later."] }]));
    assert_eq!(parts("At 403 PM CST, a severe thunderstorm was located\nnear Springfield.\n\nHAZARD...Tornado.\n\nSOURCE...Radar indicated rotation."),
        json!([{ "title": "", "lines": ["At 403 PM CST, a severe thunderstorm was located near Springfield."] }, { "title": "Hazard", "lines": ["Tornado."] }, { "title": "Source", "lines": ["Radar indicated rotation."] }]));
    assert_eq!(parts("PRIMARY THREATS INCLUDE...\n  Scattered gusts to 70 mph possible\n  A tornado or two possible")[0]["lines"], json!(["Scattered gusts to 70 mph possible", "A tornado or two possible"]));
    assert_eq!(parts("...WIND ADVISORY IN EFFECT UNTIL 6 PM...\n\nGusts up to 45 mph... stronger near the lake."),
        json!([{ "title": "", "lines": ["WIND ADVISORY IN EFFECT UNTIL 6 PM", "Gusts up to 45 mph... stronger near the lake."] }]));
    assert_eq!(parts(""), json!([]));
}

#[test]
fn the_radar_that_covers_the_place() {
    assert_eq!(state(Some(&nws(NOW)), None, NOW)["radar"], "https://radar.weather.gov/station/KLOT/standard");
    let odd = NwsData { radar: Some("../x".into()), ..nws(NOW) };
    assert!(state(Some(&odd), None, NOW)["radar"].is_null());
}

// ---------------------------------------------------------------- a service that does not answer

#[test]
fn the_last_forecast_stands_in_for_a_service_that_does_not_answer() {
    use weathadock_core::weather::{outdate, with_kept, Kept};
    let (at, later) = (NOW, NOW + HOUR);
    let (n, mut o) = (nws(at), open_meteo(at));
    let both = state(Some(&n), Some(&o), at);
    assert_eq!(with_kept(&both, &Kept::default()), both, "nothing was kept: nothing to say");

    outdate(&mut o, 10 * 60_000);
    assert!(o["current"].is_object());
    outdate(&mut o, later - at);
    assert!(o["current"].is_null(), "conditions of an hour ago are not the present ones");

    let kept = Kept { open_meteo: Some(at), ..Kept::default() };
    let s = with_kept(&build_state(&place(), Some(&nws(later)), Some(&o), None, later, &both).unwrap(), &kept);
    assert_eq!((&s["sources"]["nws"], &s["sources"]["openMeteo"]), (&json!(true), &json!(false)), "it is asked again soon");
    let says = s["error"].as_str().unwrap();
    assert!(says.starts_with("Open-Meteo did not respond. Its forecast from ") && says.ends_with(" is shown."), "{says}");
    assert!(!s["minutely"].as_array().unwrap().is_empty(), "the rain timing is still there");
    assert!(s["current"]["temp"].is_number(), "{}", s["current"]);

    let part = with_kept(&both, &Kept { hourly: Some(at), ..Kept::default() });
    assert!(part["error"].as_str().unwrap().contains("sent only part of its forecast. The rest is from "));
    assert_eq!(part["sources"]["nws"], false);
}
