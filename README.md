# WeathaDock

A translucent desktop weather widget for Windows 10 and 11, and the weather in the menu bar on a Mac.

- **On the desktop** it is a glass widget showing the current temperature, today's high and low,
  what is coming (rain or snow timing down to 15 minutes), the next hours, the next days, and
  official National Weather Service alerts.
- **When apps cover the widget** it moves to a small pill on the taskbar (or only the tray icon,
  your choice). The tray icon always shows the current temperature.
- **On a Mac** the temperature sits in the menu bar, left of the play button, with a symbol for the
  sky and the next 8 hours; an active alert shows there as a warning triangle and a few words.
- **Places can take turns**: mark two or more saved places with Rotate and they alternate on the
  taskbar or in the menu bar, 10 seconds each.
- **Click the taskbar strip, the tray icon or the menu bar** for a quick look: rain timing, the next
  hours and the week. Click anywhere else and it is gone.
- **Click anything in it, an alert, or the desktop widget** to open the full window: overview,
  48-hour chart, 14-day forecast, full alert text, and settings.

## Install

Download the `-setup.exe` file from the [latest release](https://github.com/awpmap/weathadock/releases/latest)
and run it. After that the app updates itself: it checks for new releases in the background and
offers a restart when one is ready (Settings, Updates).

On a Mac (Apple silicon, macOS 12 or later) download the `.dmg` file instead and drag WeathaDock
onto Applications. The app is not signed with a paid Apple account, so macOS stops it the first
time: open System Settings, Privacy & Security, scroll down and choose Open Anyway.

The first run asks for a US zip code. No account or API key is needed.

## Data

| Source | Used for |
|---|---|
| [National Weather Service](https://www.weather.gov/documentation/services-web-api) (api.weather.gov) | Current conditions measured at the nearest official station, forecast highs and lows, hourly forecast, forecast text, official alerts |
| [Open-Meteo](https://open-meteo.com/) | Sky conditions, 15-minute precipitation timing, UV, sunrise and sunset, days 8 to 14; current conditions where no station is close by |
| [Zippopotam.us](https://api.zippopotam.us/) | Zip code to coordinates (Open-Meteo geocoding as a fallback) |

The temperature, humidity, wind, pressure and visibility shown for "now" are measured ones
whenever an official station (an airport's, as a rule) stands within 25 km of the place, at about
the same height, and has reported in the last 90 minutes. The app says which station and when.
Without such a station they are Open-Meteo's modelled values.

If one weather source is down the app keeps working with the other. Alerts are checked every two
minutes, and the app says so when they could not be checked instead of showing "no alerts".

## Run from source

Requires [Rust](https://rustup.rs/) and [Node.js](https://nodejs.org/) 20 or newer, on Windows or macOS.

```
npm install
npm run dev
```

## Build the installer

```
npm run build
```

The installer is written to `target/release/bundle/nsis/` (on a Mac, the disk image to `bundle/dmg/`). The GitHub Actions workflow builds and
smoke-tests it on every push and pull request. It publishes a release only from `main`, when the
commit message contains `[release]` and the `version` in `src-tauri/tauri.conf.json` has no
release yet.

## How it works

| Path | Role |
|---|---|
| `src-tauri/src/main.rs` | Windows, tray, settings, refresh schedule, desktop/taskbar switching |
| `src-tauri/src/net.rs` | Zip lookup and the weather requests |
| `src-tauri/src/win32.rs` | Windows window-stack checks (is the widget covered?) |
| `src-tauri/src/macos.rs` | Mac: the menu bar item, notifications, moving into Applications |
| `src-tauri/src/updater.rs` | In-app updates from GitHub Releases |
| `src-tauri/src/bridge.js` | Connects the screens to the Rust side (`window.sky`) |
| `crates/core/` | Merging of the weather sources and the settings model, with tests |
| `src/renderer/` | The screens: `widget`, `pill`, `detail`, `setup` |
| `docs/UI-CONTRACT.md` | The data shape and API shared by both sides |

## Your data

Settings are stored in `%APPDATA%\app.weathadock.desktop\settings.json` (on a Mac in
`~/Library/Application Support/app.weathadock.desktop/`). The file never leaves your computer, and there is no account, no analytics and no telemetry. To do its job the app sends:

- the zip code you type, once, to the zip lookup service, to find its coordinates;
- those coordinates to the National Weather Service and Open-Meteo at every refresh;
- a request to GitHub for the latest release, when it checks for updates.

The same folder holds what helps when something goes wrong: `settings.backup.json` (the last
settings that loaded correctly, restored by the app itself if the main file is ever damaged; the
damaged file is kept as `settings.damaged.json`) and `crash.log` (written only if the app stops
unexpectedly). Like the settings, they stay on your PC.

## Tests

```
cargo test -p weathadock-core
```

`crates/core/tests/truth.rs` states the rules the weather on screen must obey (the "Now" column is
the current reading, a picture never contradicts its words, and so on). `tests/snapshot.rs` compares
whole results with recorded ones; after an intended change, record them again with
`WEATHADOCK_BLESS=1 cargo test -p weathadock-core --test snapshot` and review the difference.
