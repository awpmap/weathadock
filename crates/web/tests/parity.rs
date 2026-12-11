//! The JavaScript build of the core (what the iPhone web app and widget run) must answer every
//! request exactly as the native core does. tools/web/test/core.test.mjs records the requests it
//! sent and the replies it got into dist/parity.json; this replays them natively.
use serde_json::Value;

#[test]
fn javascript_build_matches_native() {
    let path = std::env::var("WEATHADOCK_PARITY").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../dist/parity.json").into());
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("no {path}: run `npm test` in tools/web first (CI does)");
        assert!(std::env::var("CI").is_err(), "parity file missing in CI");
        return;
    };
    let pairs: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert!(pairs.len() > 100, "too few recorded calls: {}", pairs.len());
    let mut bad = Vec::new();
    for (i, p) in pairs.iter().enumerate() {
        let req = p["request"].as_str().unwrap();
        let native = String::from_utf8(weathadock_web::handle(req.as_bytes())).unwrap();
        let js = p["reply"].as_str().unwrap();
        // Compare as values: key order is the same, but floats may print differently (none should).
        let a: Value = serde_json::from_str(&native).unwrap();
        let b: Value = serde_json::from_str(js).unwrap();
        if a != b || native != js {
            bad.push(format!("#{i} {}: native {} chars, js {} chars", &req[..req.len().min(60)], native.len(), js.len()));
        }
    }
    assert!(bad.is_empty(), "{} of {} calls differ:\n{}", bad.len(), pairs.len(), bad.join("\n"));
}
