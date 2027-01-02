//! weathadock-core for the iPhone web app: one entry point, JSON in and out.
//!   alloc(len) -> ptr       room for a request of `len` bytes (UTF-8 JSON); `call` takes it back and frees it
//!   call(ptr, len) -> len   runs {"fn": name, ...args}; reply {"ok": value} or {"err": text}
//!   out_ptr() -> ptr        where the reply is; valid until the next call
use std::cell::RefCell;
use serde_json::{json, Value};
use weathadock_core::{bar, settings};
use weathadock_core::weather::{self, NwsData, Reading, Station, Wind};

pub const ABI: u32 = 1;
thread_local! { static OUT: RefCell<Vec<u8>> = RefCell::new(Vec::new()); }

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len);
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

#[no_mangle]
pub extern "C" fn call(ptr: *mut u8, len: usize) -> usize {
    let input = unsafe { Vec::from_raw_parts(ptr, len, len) };
    let reply = handle(&input);
    drop(input);
    OUT.with(|o| { let mut o = o.borrow_mut(); *o = reply; o.len() })
}

/// One request, as the JavaScript side sends it, to the reply it reads back (both UTF-8 JSON).
/// Native tests call this directly to check the JavaScript build gives the same answers.
pub fn handle(input: &[u8]) -> Vec<u8> {
    let reply = match serde_json::from_slice::<Value>(input) {
        Ok(req) => match dispatch(&req) { Ok(v) => json!({ "ok": v }), Err(e) => json!({ "err": e }) },
        Err(e) => json!({ "err": format!("bad request: {e}") }),
    };
    serde_json::to_vec(&reply).unwrap_or_default()
}

#[no_mangle]
pub extern "C" fn out_ptr() -> *const u8 { OUT.with(|o| o.borrow().as_ptr()) }

fn ms(v: &Value) -> Result<i64, String> { v.as_f64().filter(|n| n.is_finite()).map(|n| n as i64).ok_or_else(|| "now: expected milliseconds".into()) }
fn num(v: &Value, what: &str) -> Result<f64, String> { v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| format!("{what}: expected a number")) }
fn arr(v: &Value) -> &[Value] { v.as_array().map(Vec::as_slice).unwrap_or(&[]) }
fn opt(v: &Value) -> Option<&Value> { (!v.is_null()).then_some(v) }

fn nws_from(v: &Value) -> Option<NwsData> {
    v.is_object().then(|| NwsData {
        time_zone: v["timeZone"].as_str().map(String::from),
        daily: arr(&v["daily"]).to_vec(),
        hourly: arr(&v["hourly"]).to_vec(),
        alerts: v["alerts"].as_array().cloned(),
        elevation: v["elevation"].as_f64(),
        radar: v["radar"].as_str().map(String::from),
    })
}
fn station_json(s: &Station) -> Value { let Station { id, name, km, elevation } = s; json!({ "id": id, "name": name, "km": km, "elevation": elevation }) }
fn station_from(v: &Value) -> Result<Station, String> {
    Ok(Station { id: v["id"].as_str().ok_or("station.id")?.into(), name: v["name"].as_str().ok_or("station.name")?.into(), km: num(&v["km"], "station.km")?, elevation: v["elevation"].as_f64() })
}
fn reading_json(r: &Reading) -> Value {
    let Reading { station, at, temp, dew, wind, pressure, visibility } = r;
    let wind = wind.as_ref().map(|w| { let Wind { speed, from, gust } = w; json!({ "speed": speed, "from": from, "gust": gust }) });
    json!({ "station": station_json(station), "at": at, "temp": temp, "dew": dew, "wind": wind, "pressure": pressure, "visibility": visibility })
}
fn reading_from(v: &Value) -> Result<Option<Reading>, String> {
    if v.is_null() { return Ok(None); }
    let wind = match &v["wind"] { Value::Null => None, w => Some(Wind { speed: num(&w["speed"], "wind.speed")?, from: w["from"].as_f64(), gust: w["gust"].as_f64() }) };
    Ok(Some(Reading { station: station_from(&v["station"])?, at: ms(&v["at"])?, temp: num(&v["temp"], "reading.temp")?, dew: v["dew"].as_f64(), wind, pressure: v["pressure"].as_f64(), visibility: v["visibility"].as_f64() }))
}

fn dispatch(r: &Value) -> Result<Value, String> {
    match r["fn"].as_str().unwrap_or("") {
        "version" => Ok(json!({ "core": env!("CARGO_PKG_VERSION"), "abi": ABI })),
        "build_state" => f_build_state(r),
        "advance" => f_advance(r),
        "strip" => f_strip(r),
        "with_alerts" => f_with_alerts(r),
        "empty_state" => f_empty_state(r),
        "ground_elevation" => f_ground_elevation(r),
        "nearby_stations" => f_nearby_stations(r),
        "level_stations" => f_level_stations(r),
        "read_station" => f_read_station(r),
        "alerts_to_announce" => f_alerts_to_announce(r),
        "alert_notice" => f_alert_notice(r),
        "open_meteo_url" => f_open_meteo_url(r),
        "ensemble_url" => f_ensemble_url(r),
        "spread_due" => f_spread_due(r),
        "read_spread" => f_read_spread(r),
        "with_spread" => f_with_spread(r),
        "place_from_zippopotam" => f_place(r),
        "place_from_geocoder" => f_geocoder(r),
        "offset_at" => f_offset_at(r),
        "settings_load" => f_settings_load(r),
        "settings_patch" => f_settings_patch(r),
        "active_location" => f_active_location(r),
        f => Err(format!("unknown function {f:?}")),
    }
}
#[inline(never)] fn f_build_state(r: &Value) -> Result<Value, String> { Ok(json!(weather::build_state(&r["loc"], nws_from(&r["nws"]).as_ref(), opt(&r["om"]), reading_from(&r["reading"])?.as_ref(), ms(&r["now"])?, &r["previous"]))) }
#[inline(never)] fn f_advance(r: &Value) -> Result<Value, String> { Ok(json!(weather::advance(&r["state"], ms(&r["now"])?))) }
#[inline(never)] fn f_strip(r: &Value) -> Result<Value, String> { Ok(bar::strip(&r["state"], &r["show"], ms(&r["now"])?).to_json()) }
#[inline(never)] fn f_with_alerts(r: &Value) -> Result<Value, String> { Ok(weather::with_alerts(&r["state"], arr(&r["features"]), ms(&r["now"])?)) }
#[inline(never)] fn f_empty_state(r: &Value) -> Result<Value, String> { Ok(weather::empty_state(r["status"].as_str().unwrap_or("loading"), r["error"].as_str(), opt(&r["loc"]))) }
#[inline(never)] fn f_ground_elevation(r: &Value) -> Result<Value, String> { Ok(json!(weather::ground_elevation(nws_from(&r["nws"]).as_ref(), opt(&r["om"])))) }
#[inline(never)] fn f_nearby_stations(r: &Value) -> Result<Value, String> { Ok(json!(weather::nearby_stations(&r["list"], num(&r["lat"], "lat")?, num(&r["lon"], "lon")?).iter().map(station_json).collect::<Vec<_>>())) }
#[inline(never)] fn f_level_stations(r: &Value) -> Result<Value, String> {
    let ground = r["ground"].as_f64();
    let mut out = Vec::new();
    for s in arr(&r["stations"]) { let st = station_from(s)?; if st.level_with(ground) { out.push(station_json(&st)); } }
    Ok(json!(out))
}
#[inline(never)] fn f_read_station(r: &Value) -> Result<Value, String> {
    let now = ms(&r["now"])?;
    Ok(match weather::read_station(&r["report"], &station_from(&r["station"])?, now) {
        Ok(reading) => json!({ "reading": reading_json(&reading), "recent": reading.recent(now) }),
        Err(why) => json!({ "skip": why }),
    })
}
#[inline(never)] fn f_alerts_to_announce(r: &Value) -> Result<Value, String> {
    let limit = r["limit"].as_u64().map_or(usize::MAX, |n| n as usize);
    let (news, record) = weather::alerts_to_announce(arr(&r["alerts"]), arr(&r["seen"]), limit);
    Ok(json!({ "news": news, "record": record }))
}
#[inline(never)] fn f_alert_notice(r: &Value) -> Result<Value, String> {
    let (title, body) = weather::alert_notice_in(&r["alert"], r["place"].as_str().unwrap_or(""), ms(&r["now"])?, r["offset"].as_i64().unwrap_or(0) as i32, r["timeZone"].as_str().unwrap_or(""));
    Ok(json!({ "title": title, "body": body }))
}
#[inline(never)] fn f_open_meteo_url(r: &Value) -> Result<Value, String> { Ok(json!(weather::open_meteo_url(num(&r["lat"], "lat")?, num(&r["lon"], "lon")?))) }
#[inline(never)] fn f_ensemble_url(r: &Value) -> Result<Value, String> { Ok(json!(weather::ensemble_url(num(&r["lat"], "lat")?, num(&r["lon"], "lon")?))) }
#[inline(never)] fn f_spread_due(r: &Value) -> Result<Value, String> { Ok(json!(weather::spread_due(&r["previous"], ms(&r["now"])?))) }
#[inline(never)] fn f_read_spread(r: &Value) -> Result<Value, String> { Ok(json!(weather::read_spread(&r["body"], ms(&r["now"])?))) }
#[inline(never)] fn f_with_spread(r: &Value) -> Result<Value, String> { Ok(weather::with_spread(&r["state"], &r["spread"], ms(&r["now"])?)) }
#[inline(never)] fn f_place(r: &Value) -> Result<Value, String> { Ok(json!(weather::place_from_zippopotam(r["zip"].as_str().unwrap_or(""), &r["body"]))) }
#[inline(never)] fn f_settings_load(r: &Value) -> Result<Value, String> { Ok(settings::load(opt(&r["stored"]).cloned())) }
#[inline(never)] fn f_settings_patch(r: &Value) -> Result<Value, String> { Ok(Value::Object(settings::sanitize_patch(&r["patch"], &r["current"]))) }
#[inline(never)] fn f_active_location(r: &Value) -> Result<Value, String> { Ok(json!(settings::active_location(&r["data"]))) }
#[inline(never)] fn f_geocoder(r: &Value) -> Result<Value, String> { Ok(json!(weather::place_from_geocoder(r["zip"].as_str().unwrap_or(""), &r["body"]))) }
#[inline(never)] fn f_offset_at(r: &Value) -> Result<Value, String> {
    Ok(json!(weather::offset_at(r["timeZone"].as_str().unwrap_or(""), r["offset"].as_i64().unwrap_or(0) as i32, ms(&r["at"])?, ms(&r["ms"])?)))
}
