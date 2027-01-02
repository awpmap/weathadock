# WeathaDock renderer contract

The main process owns data, windows and settings. Renderer pages are plain HTML/CSS/JS
(no bundler, no framework, no CDN, no remote fonts: the app must work offline and CSP is
`default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:`).
Font stack: `"Segoe UI Variable Display", "Segoe UI Variable", "Segoe UI", system-ui, sans-serif`.

## Pages (all in `src/renderer/`)

| File | Window | Notes |
|---|---|---|
| `widget.html` | Desktop widget. Frameless, sits on the desktop behind apps. About 380 px wide, height fits content. | Main visual. Never receives keyboard focus. |
| `pill.html` | Taskbar pill. Frameless, transparent, always on top, sits over the Windows taskbar. Height is exactly the window height (40 to 48 px), width fits content (about 120 to 260 px). | Shown only while apps cover the widget. |
| `detail.html` | Detail app window. Frameless, resizable, default 1000x700, min 780x560. | Tabs/sections: Overview, Hourly, 7-day, Alerts, Settings. |
| `setup.html` | First-run setup. Frameless, 520x640, not resizable. | Zip entry + look choice. |

Every page is loaded with query params: `?glass=clear|frosted&platform=win32|linux|darwin`.
Put them on `<html data-glass=… data-platform=…>` before first paint.

- `glass=clear`: the window is truly transparent (wallpaper shows through, NO blur available).
  The page paints its own translucent panel with rounded corners. Text must stay legible over
  any wallpaper (bright, dark, busy): use a dark tint panel plus subtle text shadow.
- `glass=frosted`: the OS paints blurred acrylic behind the whole window and rounds the window
  corners itself. The page should fill the window edge to edge with only a faint tint
  (no own rounded outer panel, no outer margin, no drop shadow).
- `detail.html` always behaves as frosted-capable: fill the window edge to edge with a dark
  tint around `rgba(16,20,28,0.62)`; if the OS has no acrylic the backdrop is solid near-black,
  which must also look good.
- `pill.html` is always a transparent window: in both modes paint a small rounded translucent
  capsule; keep 4 px vertical breathing room.

## `window.sky` (preload API)

```ts
sky.getState(): Promise<WeatherState>
sky.onState(cb: (s: WeatherState) => void): void          // pushed on every refresh
sky.getSettings(): Promise<Settings>
sky.onSettings(cb: (s: Settings) => void): void
sky.setSettings(patch: Partial<Settings>): Promise<Settings>
sky.lookupZip(zip: string): Promise<{ok: true, zip, city, state, lat, lon} | {ok: false, error: string}>
sky.completeSetup(v: {zip: string, glass: 'clear'|'frosted'}): Promise<{ok: boolean, error?: string}>
sky.refresh(): Promise<void>
sky.openDetail(section?: 'overview'|'hourly'|'daily'|'alerts'|'settings'): void
sky.onNavigate(cb: (section: string) => void): void       // detail.html: main asks to show a section
sky.windowControl(action: 'close'|'minimize'|'maximize'): void   // detail + setup title bar buttons
sky.moveBy(dx: number, dy: number): void                  // widget + pill: drag the window (screen px deltas)
sky.dragEnd(): void                                       // persist position after a drag
sky.setContentSize(width: number, height: number): void   // widget + pill: fit window to content (CSS px)
sky.setTrayIcon(dataUrl: string): void                    // widget only, see below
sky.quit(): void
```

When `window.sky` is undefined (page opened in a plain browser for design work) load
`mock.js`, which must define a compatible `window.sky` backed by sample data, with a
`?scenario=` switch: `clear-day`, `rain-soon`, `snow-night`, `severe-alert`, `loading`, `error`.

### Dragging (widget and pill)
Do NOT use `-webkit-app-region: drag` there (it swallows clicks). On pointerdown capture the
pointer; once movement exceeds 4 px treat it as a drag and send `sky.moveBy(dx, dy)` with
`screenX/screenY` deltas per pointermove; on release call `sky.dragEnd()`. A press without
movement is a click. `detail.html` and `setup.html` DO use `-webkit-app-region: drag` on the
header (and `no-drag` on buttons).

### Click targets (widget and pill)
Clicking opens the detail window on the matching section: alert banner → `alerts`, hourly strip →
`hourly`, day rows → `daily`, anything else → `overview`. Pill click → `overview` (or `alerts`
if the alert badge is clicked).

### Content size
Widget and pill call `sky.setContentSize(w, h)` after each render and when their size changes
(ResizeObserver on the root). Widget width is fixed at 380; only height varies. Do not
animate the outer size.

### Tray icon (widget.js)
After each state update draw the current temperature (digits only, e.g. `72`, no degree sign
if 3 chars) on a 64x64 canvas: bold white text filling the square, soft dark outline so it
reads on light and dark taskbars; when there is an active alert add a small amber/red dot in
the top-right corner. Call `sky.setTrayIcon(canvas.toDataURL('image/png'))`. If there is no
temperature draw a simple cloud glyph.

## Types

```ts
type Settings = {
  zip: string | null
  glass: 'clear' | 'frosted'
  placement: 'desktop' | 'taskbar'     // desktop widget, or a strip docked at the left end of the taskbar (pill window; see getDock)
  coveredMode: 'taskbar' | 'tray'      // where it goes when apps cover the widget: taskbar pill + tray, or tray only
  showWidget: boolean
  launchAtLogin: boolean
  alertNotifications: boolean
  refreshMinutes: 5 | 10 | 15 | 30
}

type IconKey = 'clear' | 'mostly-clear' | 'partly-cloudy' | 'cloudy' | 'fog' | 'drizzle'
  | 'rain' | 'heavy-rain' | 'thunderstorm' | 'snow' | 'sleet' | 'wind'

type WeatherState = {
  status: 'loading' | 'ok' | 'error'     // 'error' only when there is no data at all
  error: string | null                   // human readable; may be set with status 'ok' + stale true
  stale: boolean                         // last refresh failed, showing older data
  updatedAt: string | null               // ISO
  sources: { nws: boolean, nwsDaily: boolean, openMeteo: boolean }   // which sources answered on the last refresh (revision 14)
  location: { zip: string, city: string, state: string, lat: number, lon: number, timeZone: string } | null
  current: {
    temp: number | null                  // all temps °F, already rounded
    feelsLike: number | null
    condition: string                    // "Partly Cloudy"
    icon: IconKey
    isDay: boolean
    humidity: number | null              // %
    dewPoint: number | null
    windSpeed: number | null             // mph
    windGust: number | null
    windDir: string | null               // "NW"
    pressure: number | null              // inHg, 2 decimals
    visibility: number | null            // miles
    uvIndex: number | null
  } | null
  today: {
    high: number | null
    low: number | null
    sunrise: string | null               // ISO
    sunset: string | null
    summary: string                      // NWS detailed forecast sentence(s) for the current period
  } | null
  nextPrecip: {                          // "incoming weather"
    kind: 'rain' | 'snow' | 'mix' | 'storm' | null   // null = nothing in the next 12 h
    isNow: boolean                       // precipitating right now
    startsAt: string | null              // ISO
    endsAt: string | null
    minutesUntil: number | null
    headline: string                     // ready to show: "Rain starting in 25 min", "Snow until 9 PM", "Dry for the next 12 hours"
    certainty: 'timed' | 'possible' | 'likely' | 'chance' | null   // what it rests on, see revision 10
  }
  minutely: Array<{ time: string, precip: number, kind: 'rain' | 'snow' | 'mix' | null }>   // 15-min steps, next 6 h, precip in inches per 15 min
  hourly: Array<{                        // next 48 h
    time: string, temp: number, feelsLike: number | null, icon: IconKey, isDay: boolean,
    condition: string, precipProb: number | null, precipAmount: number | null,   // % and inches of water
    snowAmount: number | null,           // inches of new snow on the ground in this hour
    windSpeed: number | null, windDir: string | null, humidity: number | null
  }>
  daily: Array<{                         // 7 days, first is today
    date: string                         // "2026-11-18"
    name: string                         // "Today", "Thu"
    high: number | null, low: number | null
    icon: IconKey, condition: string, precipProb: number | null
    dayText: string, nightText: string   // NWS detailed forecasts (may be "")
    nightIcon?: IconKey                  // the night's own picture (NWS night period), drawn as night
    dayPart?: false                      // icon and condition are the night's (evening): draw them as night
    sunrise: string | null, sunset: string | null
  }>
  alerts: Array<{                        // official NWS alerts, most severe first
    id: string, event: string            // "Winter Storm Warning"
    severity: 'Extreme' | 'Severe' | 'Moderate' | 'Minor' | 'Unknown'
    urgency: string, certainty: string
    headline: string, description: string, instruction: string   // description/instruction are multi-paragraph plain text with \n
    onset: string | null, ends: string | null, expires: string | null
    sender: string, areaDesc: string
  }>
}
```

All times are ISO strings with offset; format them in `location.timeZone` with `Intl.DateTimeFormat`.

---

# Revision 2 (supersedes anything above that conflicts)

## Transparency rules
- **App windows are solid.** `detail.html` and `setup.html` are opaque windows (background
  `#121722`); they never show the desktop. No acrylic, no translucency there.
- **New default widget style `glass=none`:** "fully transparent, like TranslucentTB". The widget
  paints NO panel, NO tint, NO border, NO card backgrounds: only text, icons, bars and hairlines
  floating directly on the wallpaper. Legibility over any wallpaper (white, black, busy photo)
  must come from text shadows / soft dark halos on glyphs and icons only. Small functional chips
  may keep their own fill where colour carries meaning (alert banner, precipitation bars, range bars).
  The taskbar pill in `none` mode likewise has no capsule background (alert badge keeps its fill).
- `Settings.glass` is now `'none' | 'clear' | 'frosted'`; the query param is `glass=none|clear|frosted`
  (`boot.js` must accept `none` and treat unknown values as `none`). `clear` and `frosted` remain
  as optional widget styles, labelled e.g. "Transparent" (none, default), "Tinted glass" (clear),
  "Frosted" (frosted). The style applies to the desktop widget and pill only.

## Multiple locations
```ts
type Place = { zip: string, city: string, state: string }
sky.getLocations(): Promise<{ locations: Place[], activeZip: string | null }>
sky.onLocations(cb: (v: { locations: Place[], activeZip: string | null }) => void): void
sky.addLocation(zip: string): Promise<{ ok: true, place: Place } | { ok: false, error: string }>   // validates the zip, adds it and makes it active
sky.removeLocation(zip: string): Promise<void>     // the last remaining location cannot be removed (main ignores it)
sky.setActiveLocation(zip: string): Promise<void>  // main pushes a new state (cached or 'loading') then refreshes
```
- `WeatherState.location` is always the active place. All surfaces show the active place.
- `Settings.zip` is read-only now (mirrors `activeZip`); do not send `zip` in `setSettings`.
- Detail window: a locations manager (list with select / remove, add by zip with inline
  validation) and a quick switcher that is always reachable (e.g. the location name in the
  header opens a menu). Widget: when there is more than one location, an unobtrusive way to
  switch (e.g. click the city name to cycle, or small prev/next chevrons); never shown with one.
- `completeSetup({ zip, glass })` is unchanged; setup offers the three widget styles with
  Transparent preselected.

## Fetch button
- `sky.refresh()` resolves when the fetch has finished (state is pushed through `onState`).
- Widget: a small refresh button beside the "Updated …" time; detail: a clearly labelled
  "Refresh" button in the header. Both spin while the promise is pending and are disabled meanwhile.
- Clicking the big temperature on the widget opens the detail window (`overview`), as before.

## Widget layouts (Revision 2 addition)
- `Settings.layout: 'full' | 'compact' | 'wide' | 'minimal'` (default `'full'`), changed through
  `setSettings({ layout })` and pushed through `onSettings`; the widget re-renders live.
  - `full`: everything (current temp, high/low, incoming weather + timeline, hours, days, alerts). Vertical.
  - `compact`: current temp, condition, high/low, incoming-weather line, alert chip. Small vertical block.
  - `wide`: horizontal strip: current block on the left, next hours and/or days to the right.
  - `minimal`: just icon + big temperature + high/low (alert shown as a small badge).
- Layouts are chosen in the Settings section of the detail window with small visual previews.
  They apply to every glass style, but design them first for `glass=none`.
- The widget is no longer fixed at 380 wide: `sky.setContentSize(w, h)` now sets both
  (main clamps width to 140..900 and height to 60..900).

## Covered mode is either/or (Revision 2 addition)
`Settings.coveredMode` is now strictly one or the other, default `'tray'`:
- `'tray'`: the tray icon shows the temperature number; no taskbar pill.
- `'taskbar'`: the taskbar pill shows the weather; the tray icon is the plain app icon (main
  handles that; the widget keeps calling `setTrayIcon` as before).
Settings copy must present it as a choice between "Tray temperature" and "Taskbar pill", never "both".

## In-app updates (Revision 2 addition)
```ts
type UpdateState = {
  version: string                       // running version, e.g. "1.0.0"
  status: 'unsupported' | 'idle' | 'checking' | 'available' | 'downloading' | 'up-to-date' | 'error'
  newVersion: string | null, percent: number | null, error: string | null, checkedAt: string | null
}
sky.getUpdateState(): Promise<UpdateState>
sky.onUpdateState(cb: (u: UpdateState) => void): void
sky.checkForUpdates(): Promise<UpdateState>   // only looks; nothing is downloaded
sky.installUpdate(): void                     // only when 'available': downloads it and restarts into it
```
Settings gets an "Updates" group: current version, a "Check for updates" button, live status
(checking, downloading NN%, up to date as of time, error text), and a prominent "Update now" button
when `available`, which is the person's word to download and install it. `unsupported` means this copy
cannot update itself (development run or the plain zip): say "Updates are available in the installed
version" and hide the buttons. When `available`, also show a small unobtrusive "Update available"
button in the detail window chrome. Until 1.1.38 a check downloaded what it found (`ready`).

---

# Revision 3: customizable widget (v1.1)

`Settings.widget` is the single source of truth for what the desktop widget shows and how it is
arranged. The four v1 layouts become presets that write this object; any manual change sets
`Settings.layout` to `'custom'`.

```ts
type WidgetConfig = {
  orientation: 'vertical' | 'horizontal'   // stack sections top to bottom, or flow them left to right
  size: 'small' | 'medium' | 'large' | 'xlarge'   // overall scale of the widget
  align: 'left' | 'center' | 'right'       // text/content alignment within the widget
  ink: 'light' | 'dark'                    // light text for dark wallpapers, dark text (light halo) for bright ones
  hours: 4 | 6 | 8 | 12                    // how many hours in the hourly strip
  days: 3 | 5 | 7                          // how many days in the daily list
  show: {                                  // every element is individually toggleable
    location, updated, refresh, icon, temp, condition, highLow, feelsLike,
    incoming,   // the "rain starting in 25 min" line
    timeline,   // the precipitation bar chart
    hourly, daily, alerts,
    wind, humidity, uv, sun                // extra stats, off by default (sun = sunrise/sunset)
  : boolean }
}
Settings.widget: WidgetConfig
Settings.layout: string      // preset id ('full', 'compact', 'wide', 'minimal', plus new presets you add) or 'custom'
sky.setSettings({ widget: Partial<WidgetConfig>, layout?: string })   // main merges `widget` (and `show`) over the stored config and validates it
```

Rules:
- The widget must render sensibly for ANY combination, including everything off except one
  element, horizontal with many sections, and nothing at all (show a tiny placeholder that still
  opens the app). The window size follows the content (`setContentSize`), width 140..900, height 60..900;
  horizontal layouts must wrap or trim rather than exceed 900.
- Presets: keep the four from v1 and add more distinct ready-made styles (for example a slim
  one-line "ticker", a "forecast" style with days only, a centered "hero" temperature). A preset
  is just a `WidgetConfig`; define them in one shared file used by both the widget and Settings.
- Settings (solid detail window) gets a "Customize widget" area: preset gallery, orientation,
  size, alignment, text colour, hour/day counts, and a grouped list of toggles for every element,
  with a LIVE PREVIEW of the widget that updates instantly, shown over a selectable sample
  backdrop (dark, bright, photo-like) so people can judge legibility. Changes apply to the real
  widget immediately. Include "Reset to preset".
- The taskbar pill is not affected by `widget` config.
- Mock: add `widget` to mock settings and a `?widget=<url-encoded JSON>` design param.

---

# Revision 4: quality-of-life pass (ships together with Revision 3)

Guiding words from the person: "need a smooth clean sleek experience, lightweight as-well dont
add a bunch of" extras. So: polish and small conveniences only. No new dependencies, no
continuous animation loops, no decorative features.

## Polish requirements
- **Optical sizing and alignment.** Reported bug: in the minimal layout the weather icon is
  visibly smaller than the temperature digits and the degree sign, so the pair looks offset.
  Wherever an icon sits beside the big temperature (every preset and any custom combination,
  every size) the icon's visual height must match the digits' cap height and share their optical
  centre line; the degree sign must not make the number look taller than the icon. Apply the same
  care to every icon+text pair in the widget, pill, detail window and setup (baseline or centre
  alignment chosen deliberately, consistent gaps).
- Smoothness: state changes (refresh, location switch, layout change) must not flash, jump or
  reflow visibly; keep transitions short and subtle; respect reduced motion.

## New settings (main already implements the behaviour)
```ts
Settings.lockPosition: boolean      // widget cannot be dragged
Settings.snapToEdges: boolean       // widget snaps to screen edges while dragging (default true)
Settings.widgetOnTop: boolean       // keep the widget above other windows instead of on the desktop
Settings.widgetOpacity: number      // 30..100 (%), whole widget
sky.showContextMenu(): void         // widget + pill: call on right-click (contextmenu event); main shows a native menu
```
- Settings UI: put opacity (slider) with the other design options in "Customize widget";
  lock position, snap to edges and keep above other windows in a compact "Behaviour" group.
- When `lockPosition` is on, the widget should not show a move cursor or start a drag.
- Detail window keyboard: Ctrl+R refreshes, Ctrl+1..5 switch sections, Esc closes an open menu.
- Main now remembers the detail window's size and position and shows the last forecast
  instantly at startup; nothing needed from the renderer.

## Revision 5: taskbar dock

`Settings.placement = 'taskbar'` replaces the desktop widget with the pill window docked in the free
space left of the Start button. `sky.getDock()` / `sky.onDock(cb)` give `{ room, light }`: the logical
pixels available (0 when the taskbar has no free stretch, in which case the pill keeps its place by
the tray) and whether the taskbar is light. From 1.1.39 main looks again whenever the
taskbar changes, so `room` changes while the strip is up, down to 95 when the taskbar is full. `Settings.taskbar = { condition, highLow, hint: boolean, hours: 0|2|4|6|8 }`
chooses what the strip shows, and on a Mac the menu bar; patch it as a whole object. The pill drops hours, then the words, then the hint to fit.

## Revision 6: mouse battery (removed)

The mouse battery level was removed in 1.1.29, with `Settings.mouseBattery`, `sky.getBattery()`,
`sky.getBatteryLog()` and `sky.onBattery()`.

## Revision 7: a state that follows the clock

Main now works out what is shown from the data it fetched last and the present time, so no page
has to age anything itself. `crates/core/tests/truth.rs` holds these rules as tests.

Additions to `WeatherState` (everything else keeps its shape):

```ts
  utcOffset: number                      // the place's UTC offset, in seconds
  sources: { nws: boolean, openMeteo: boolean, alerts: boolean }   // alerts: checked successfully within the last 20 minutes
  alertsAt: string | null                // ISO, the last successful alerts check
  nwsHigh: { date: string, value: number } | null   // for main only: the Weather Service's high for today
  // nextPrecip gains:
  chance: number | null                  // set when the heads-up rests on the hourly chance of precipitation
  // each alert gains:
  replaces: string[]                     // ids of the messages this alert takes the place of
```

What main guarantees, and what the pages must keep to:

- **One source for each thing shown.** `current` is Open-Meteo's reading (the forecast for the
  present hour when Open-Meteo is unavailable). Highs, lows, the hourly and daily rows and their
  words are the Weather Service's, and every `icon` is derived from the words beside it, so the
  two cannot disagree. `feelsLike` is wind chill in the cold and heat index in the heat, as the
  Weather Service works them out. After sunset "Sunny" reads "Clear".
- **"Now" is `current`.** `hourly[0]` is the hour we are in and repeats `current` for temp,
  feelsLike, icon, isDay, condition, wind and humidity. Label it "Now".
- **Today's range contains now.** `today.high` and `today.low` always include `current.temp`.
  After midnight the low is the low of the night in progress; the evening keeps the day's high.
- **Rain timing.** `minutely` holds up to 12 hours (48 steps); charts draw the first 24. A lone
  step with a trace counts as dry, so bars and headline agree. With nothing in the 15-minute data
  but an hour the forecast calls likely wet, the headline reads "Rain likely around 5 PM (70%)"
  with `chance` set and `isNow` false: show no minute counts for it.
- **Time passing.** Between fetches main advances the state: hours that have passed drop off,
  days roll over at local midnight, alerts that have ended disappear. After 90 minutes without
  fresh data `current` takes the forecast for the present hour, and what only a reading can tell
  (gust, pressure, visibility, UV index, dew point) becomes null. Show "Not reported" for those.
- **Offline.** `stale` is set only when a refresh the person asked for failed, or the data is
  older than two refresh intervals. Every layout then says from when: "Offline · 2:31 PM".
- **Alerts.** They are checked every two minutes on their own. An alert ends at `ends`;
  `expires` only says when that message is due to be replaced and is never shown as the end.
  While `sources.alerts` is false, never say "No active alerts".
- Detail window keyboard: Ctrl+1..6 follow the order of the sidebar.

## Revision 8: measured where a station is near

`current` gains two fields. Both are null unless a station's report is behind the numbers:

```ts
  observedAt: string | null              // ISO: when the station took its report
  station: { id: string, name: string, miles: number } | null   // "KMDW", "Chicago Midway Airport", 9.8
```

- **Measured where it can be.** When an official station (one with a four-character identifier,
  such as an airport's) stands within 25 km of the place and within 150 m of its height, and its
  latest report is at most 90 minutes old, `current` carries what the station measured:
  temperature, dew point and the humidity that follows from those two, the wind as one set
  (speed, direction, gusts), pressure and visibility. `feelsLike` is worked out from the measured
  values. Anything the station left out stays the model's, kept in step with the rest: the dew
  point is never above the temperature, and calm air has no direction. Otherwise `current` is
  Open-Meteo's, as in Revision 7.
- **The newest when the nearest is late.** When the nearest station's report is more than an hour
  old, the next ones (three in all) are asked, and the first with a report from within the hour is
  used. When none has one, the newest report within the 90 minutes is.
- **The sky stays with the rain timing.** `condition`, `icon`, `isDay` and `uvIndex` are never
  the station's. The words must agree with the 15-minute rain timing beside them, and that is
  Open-Meteo's.
- **Say where and when.** Where the detail window shows the current conditions it names the
  station and how far off it stands: "Measured 1:53 PM at a station 10 miles away (Chicago
  Midway Airport)", the time first so that a long name is cut short before the time is, and the
  distance so that the name is not taken for the place. Settings, under Data sources, says which station is in
  use, or that none close by has a recent report. The widget, the strip and the tray stay as
  they are.
- **Time passing.** When `current` takes the forecast for the present hour after 90 minutes
  without fresh data, `observedAt` and `station` become null with the readings.

## Revision 9: how much an alert expects

- **`alerts[].amount`** is how much snow, ice or rain the alert's own text says will fall, as
  shown: "Snow 4–8 in", "Snow 2–4 in · ice ¼ in", "Rain up to 2 in", "Ice glaze", or "" when
  the text states no amount. Amounts that have already fallen and rates per hour are left out.
  Only the alert's figures are used, never the model's, so the two cannot disagree.
- **Where:** the docked strip shows it under the alert's name (it stays when room is short; the
  name is cut first), the tray tooltip and the notification add it, and the detail window shows
  it on the overview banner and as an "Expected" chip on the alert.

## Revision 9: places that take turns, and the Mac

- `Settings.rotate: string[]`: ZIP codes of saved places that take turns on the taskbar strip or in
  the Mac's menu bar, 10 seconds each (`crates/core/src/bar.rs`). Fewer than two: no rotation, the
  selected place shows. The rest of the app always shows the selected place.
- `sky.getBar()` / `sky.onBar(cb)` give the strip `{ label, state, strip }` (`strip`: revision 10). `label` is the place's name
  while places take turns (its ZIP code when two of them share a town's name), otherwise null.
  `pill.html` uses this instead of `getState` / `onState`. Clicking the strip selects the place shown.
- On a Mac (`data-platform="darwin"`) only `detail.html` and `setup.html` exist. The menu bar item
  is native (`src-tauri/src/macos.rs`). It shows what `Settings.taskbar` chooses, as far as
  about a third of the screen's width and the menus of the app in front allow: hours go first, then
  the words. On a Mac the conditions and the high and low start switched off. The system draws the window buttons at the top left, so
  `.winctl` is hidden. `data-mac-only` and `data-win-only` mark what belongs to one system.

## Revision 10: what matters most, and how sure it is

- **Order of `alerts`.** By what asks for action now: a warning in effect; a tornado or severe
  thunderstorm watch in effect; a warning still to come; an advisory or statement in effect; the
  rest. Severity decides only within a step, so a Tornado Watch never hides a Severe Thunderstorm
  Warning.
- **`nextPrecip.certainty`** says what the heads-up rests on. `timed`: the 15-minute model, so
  minutes and clock times hold. `possible`: that model alone, while the hourly chance is under 30%.
  `likely` (50% or more) and `chance` (20 to 49%): the hourly chance, so no minute counts. "Dry" is
  only said when every chance in the period is under 20%, and that is also the lowest chance shown
  beside an hour or a day.
- **`hourly[].snowAmount`** is the depth of new snow. Show it instead of `precipAmount`, which is
  the water in it. Both are what falls during the hour that starts at `time`.
- **`strip`** holds the words of the taskbar strip, worked out in `crates/core/src/bar.rs` for
  Windows and the Mac alike, so that the two cannot differ:
  `{ top, feels, below, belowShort, alert: { lead, sub, severity, more, badge } | null, hint: { kind, text } | null }`.
  There is one place for a message. It goes to a warning; then rain or snow within 90 minutes or
  falling; then an advisory in effect; then "Alerts not checked" (`kind: 'unchecked'`); then later
  rain or snow; then a watch. An alert that gives way keeps its badge (`badge: true`).
- **Say what is missing.** When a source did not answer, or alerts could not be checked, every page
  of the detail window says so at the top, and the daily page names the source it really used.
- **From 18:00 at the place** the strip gives tonight's low and tomorrow's high in place of
  today's high and low. `feels` is set when it is 10 degrees or more from the temperature.

## Revision 11: days 8 to 14

- **`outlook`** lists the days after the seven in `daily`: `{ date, name, high, low, icon, condition, precipProb }`,
  from Open-Meteo alone, since the Weather Service looks a week ahead. It is empty when Open-Meteo
  did not answer, and missing from forecasts kept by earlier versions.
- It is shown only in the detail window and in the iPhone app, apart from the week, faded, and
  with a line saying how far such a forecast can be trusted (about half the time at ten days and
  beyond, says NOAA). Never on the strip, in the menu bar or in the widget.

## Revision 12: the quick look

- **`quick.html`** is a panel 360 px wide that opens beside the taskbar strip, the tray icon or the
  menu bar item when one of them is clicked: the alert, rain or snow timing, the next hours and the
  week, drawn by `widget-view.js`. It reports its height with `setContentSize`, and the app then
  places and shows it.
- From the pill, `openDetail('alerts')` still opens the full window. Every other section opens the
  quick look, and a second click closes it.
- From the quick look, `openDetail(section)` closes it and opens the full window there, and
  `windowControl('close')` (Escape) closes it. So does a click anywhere else.
- The desktop widget shows all of this already, so a click on it opens the full window as before.

## Revision 13: notices, radar, amounts, ranges

- **Settings** `alertLevel` (`all` | `warnings`), `rainNotices` (boolean, off at first) and
  `quietHours` (`{ on, from, to }`, whole hours by the computer's clock). In quiet hours only warnings
  come through; other alerts are announced afterwards if they still hold, and rain is not announced.
  Rain or snow is announced about 15 minutes ahead, only when `nextPrecip.certainty` is `timed`, and
  at most once in two hours for a place. A click on a notification opens its place.
- **`radar`** is the address of the Weather Service's page for the radar that covers the place, or
  null. Pages ask for it with `sky.openRadar()`; they never pass an address.
- **`daily[].amount`** is what the forecasters' own text says will fall that day and night
  ("Snow 3–7 in"), or "". Under half an inch of snow or a quarter inch of rain is left out.
- **`alerts[].parts`** is the description as `[{ title, lines }]` ("What", "Where", "Impacts").
- **`outlook[].highRange` and `lowRange`** are `[low end, high end]`: 8 in 10 of the 51 runs of the
  European ensemble (Open-Meteo, asked every 6 hours) fall inside. `high` and `low` are then the
  middle of the runs. They are missing when the ensemble did not answer.

## Revision 14: pauses, strength, kept forecasts

- **`nextPrecip`** gains `intensity` (`light` | `heavy` | null), and `resumesAt` and `resumesKind`: after
  `endsAt` it falls again from then on, so do not say that it ends. With `isNow` true and `kind` null only
  a trace is falling: say nothing of "no rain expected".
- **`sources.nws`** is true when both the daily and the hourly forecast came; `sources.nwsDaily` says who
  the days ahead are from. When a service does not answer, its last forecast is shown for up to two
  hours. Its source is then still false, and `error` says from when the forecast is.
- **Alerts** are called by their `topic` when they have one, with `event` in the line below.
- **`strip`**: a warning for later, or one that lasts for more than 12 hours, gives way to rain or snow
  within 90 minutes. One for a danger that strikes within minutes (tornado, severe thunderstorm, flash
  flood) never does.
