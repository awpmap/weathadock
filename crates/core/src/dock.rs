//! Where the weather docked on the taskbar goes, from what the taskbar says about its buttons.
//!
//! The taskbar's answers are not always sound: while it is busy, hidden or moving its buttons it may
//! give none. A strip that acted on every answer once came and went by itself (1.1.16). So a home
//! once found is only left for another one, or when the person moves their icons to the left; a
//! missing answer, or a full taskbar, never takes the strip away.

/// A taskbar's edges in physical px: left, top, right, bottom.
pub type Bar = (i32, i32, i32, i32);

/// The docked strip's place: where it starts (physical px), and how wide it may be (logical px).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Home {
    pub x: i32,
    pub room: u32,
    pub bar: Bar,
}

/// The stretch a strip needs to settle in, what is left to it at the least when the taskbar fills up
/// afterwards (the picture, the temperature and an alert's badge), and what it can use at the most.
const SETTLE: i32 = 150;
const LEAST: i32 = 95;
const MOST: i32 = 1060;

/// The strip's home, or `None` when it belongs beside the tray icons. `free` is the empty stretch left
/// of the Start button, if the taskbar said; `centered` whether its icons are in the middle.
pub fn home(free: Option<(i32, i32)>, before: Option<Home>, bar: Bar, centered: bool, scale: f64) -> Option<Home> {
    let margin = ((bar.3 - bar.1) as f64 * 0.25) as i32;
    let found = free.map(|(left, right)| (left + margin, ((right - left - 2 * margin) as f64 / scale) as i32));
    if let Some((x, room)) = found.filter(|f| f.1 >= SETTLE) {
        return Some(Home { x, room: room.min(MOST) as u32, bar });
    }
    let before = before.filter(|h| centered && h.bar == bar)?;
    Some(Home { room: found.map_or(before.room, |f| f.1.max(LEAST) as u32), ..before })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: Bar = (0, 1032, 1920, 1080);
    const AT: Home = Home { x: 12, room: 676, bar: BAR };

    #[test]
    fn a_home_is_found_and_follows_the_start_button() {
        assert_eq!(home(Some((0, 700)), None, BAR, true, 1.0), Some(AT));
        assert_eq!(home(Some((0, 420)), Some(AT), BAR, true, 1.0), Some(Home { room: 396, ..AT }));
        assert_eq!(home(Some((0, 700)), None, BAR, true, 1.25).unwrap().room, 540, "in logical pixels");
        assert_eq!(home(Some((160, 700)), Some(AT), BAR, true, 1.0), Some(Home { x: 172, room: 516, bar: BAR }), "the Widgets button was switched on");
    }

    #[test]
    fn no_answer_and_a_full_taskbar_never_take_the_strip_away() {
        assert_eq!(home(None, Some(AT), BAR, true, 1.0), Some(AT));
        assert_eq!(home(Some((0, 90)), Some(AT), BAR, true, 1.0), Some(Home { room: 95, ..AT }));
        assert_eq!(home(Some((0, 0)), Some(AT), BAR, true, 1.0), Some(Home { room: 95, ..AT }));
    }

    #[test]
    fn icons_on_the_left_send_it_to_the_tray() {
        assert_eq!(home(Some((0, 4)), Some(AT), BAR, false, 1.0), None);
        assert_eq!(home(Some((0, 4)), None, BAR, true, 1.0), None, "no room from the start");
        assert_eq!(home(None, None, BAR, true, 1.0), None);
        assert_eq!(home(None, Some(AT), (0, 1392, 2560, 1440), true, 1.0), None, "another screen size");
    }
}
