//! Denial's desktop idle policy and power-button preferences.

use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{AppContext, Context, SharedString};
use serde_json::{Value, json};

use super::panel::screen_off;
use super::{Dialog, Settings};
use crate::catalog::{self, Item};
use crate::denial;

const MIN: u32 = 30;
const MAX: u32 = 7200;
const LOCK: (&str, u32) = ("power.idleLockTimeoutSeconds", 960);
const DISPLAY: (&str, u32) = ("power.idleDpmsTimeoutSeconds", 900);
/// How long after the screen went dark the system sleeps, whatever turned it
/// off: Denial counts it from that moment, apart from the other two.
const SUSPEND: (&str, u32) = ("power.idleSuspendAfterScreenOffSeconds", 900);
/// On battery; each follows its plugged-in timer until set.
const BATTERY_DISPLAY: (&str, u32) = ("power.onBattery.idleDpmsTimeoutSeconds", 900);
const BATTERY_SUSPEND: (&str, u32) = ("power.onBattery.idleSuspendTimeoutSeconds", 900);
const BATTERY_DISPLAY_ON: &str = "power.onBattery.idleDpmsEnabled";
const BATTERY_SUSPEND_ON: &str = "power.onBattery.idleSuspendEnabled";
const TIMERS: &[u32] = &[
    30, 60, 120, 180, 300, 600, 900, 960, 1200, 1800, 2700, 3600, 5400, 7200,
];
/// Sleep after the screen turns off, from a minute.
const SUSPEND_TIMERS: &[u32] = &[
    60, 120, 180, 300, 600, 900, 1200, 1800, 2700, 3600, 5400, 7200,
];
const MODES: &[(&str, &str)] = &[
    ("systemDefault", "System default"),
    ("s2idle", "Suspend to idle"),
    ("shallow", "Standby"),
    ("deep", "Suspend to RAM"),
];
const SLEEPS: &[(&str, &str)] = &[
    ("suspend", "Suspend"),
    ("hibernate", "Hibernate"),
    ("suspendThenHibernate", "Suspend then hibernate"),
];
const PRESS: &[(&str, &str)] = &[
    ("dpms", "Turn off display"),
    ("suspend", "Suspend"),
    ("hibernate", "Hibernate"),
    ("powerOff", "Power off"),
];
const HOLD: &[(&str, &str)] = &[
    ("nothing", "Do nothing"),
    ("powerMenu", "Power menu"),
    ("suspend", "Suspend"),
    ("hibernate", "Hibernate"),
    ("powerOff", "Power off"),
];

fn timer_for(key: &str) -> Option<(&'static str, u32)> {
    match key {
        "power.lockTimeout" => Some(LOCK),
        "power.displayTimeout" => Some(DISPLAY),
        "power.suspendTimeout" => Some(SUSPEND),
        "power.batteryDisplayTimeout" => Some(BATTERY_DISPLAY),
        "power.batterySuspendTimeout" => Some(BATTERY_SUSPEND),
        _ => None,
    }
}

/// The plugged-in timer a battery timer shows until it is set.
fn follows(timer: (&'static str, u32)) -> Option<(&'static str, u32)> {
    if timer == BATTERY_DISPLAY {
        Some(DISPLAY)
    } else if timer == BATTERY_SUSPEND {
        Some(SUSPEND)
    } else {
        None
    }
}

/// Which deeper sleeps logind offers here, as Settings last found: one bit
/// for hibernate, one for suspend then hibernate.
static DEEPER_SLEEPS: AtomicU8 = AtomicU8::new(0);
const HIBERNATE: u8 = 1;
const SUSPEND_THEN_HIBERNATE: u8 = 2;

/// Asks logind once which deeper sleeps it offers.
pub(super) async fn probe_sleeps() {
    let mut found = 0;
    if can("CanHibernate").await {
        found |= HIBERNATE;
    }
    if can("CanSuspendThenHibernate").await {
        found |= SUSPEND_THEN_HIBERNATE;
    }
    DEEPER_SLEEPS.store(found, Ordering::Relaxed);
}

fn offered(word: &str) -> bool {
    let sleeps = DEEPER_SLEEPS.load(Ordering::Relaxed);
    match word {
        "hibernate" => sleeps & HIBERNATE != 0,
        "suspendThenHibernate" => sleeps & SUSPEND_THEN_HIBERNATE != 0,
        _ => true,
    }
}

fn choice_for(
    key: &str,
) -> Option<(
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
)> {
    match key {
        "power.suspendMode" => Some(("power.suspendMode", "deep", MODES)),
        "power.idleSleep" => Some(("power.idleSleep", "suspend", SLEEPS)),
        "power.press" => Some(("power.powerButtonAction", "dpms", PRESS)),
        "power.hold" => Some(("power.powerButtonLongPressAction", "powerMenu", HOLD)),
        _ => None,
    }
}

/// A timer as the document holds it. Each stands alone: sleep counts from
/// the screen going dark, so it is held neither above the display timeout
/// nor above the lock. Battery timers follow their plugged-in timer until set.
fn seconds(document: &Value, timer: (&'static str, u32)) -> u32 {
    let (path, fallback) = timer;
    match denial::at(document, path).as_u64() {
        Some(seconds) => seconds.clamp(u64::from(MIN), u64::from(MAX)) as u32,
        None => follows(timer).map_or(fallback, |plugged| seconds(document, plugged)),
    }
}

/// The values a timer offers: its list and the one it holds now.
fn timer_choices(timer: (&str, u32), current: u32) -> Vec<u32> {
    let listed = if timer == SUSPEND || timer == BATTERY_SUSPEND {
        SUSPEND_TIMERS
    } else {
        TIMERS
    };
    let mut choices = listed.to_vec();
    choices.push(current);
    choices.sort_unstable();
    choices.dedup();
    choices
}

async fn can(method: &str) -> bool {
    let Ok(bus) = zbus::Connection::system().await else {
        return false;
    };
    let Ok(reply) = bus
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            method,
            &(),
        )
        .await
    else {
        return false;
    };
    matches!(reply.body().deserialize::<&str>(), Ok("yes" | "challenge"))
}

impl Settings {
    /// Whether this computer has a battery of its own: then its display-off
    /// and sleep come in a plugged-in and an on-battery set.
    fn has_battery(&self) -> bool {
        self.power
            .state
            .as_ref()
            .is_some_and(|state| state.battery.is_some())
    }

    /// Whether a Power page row shows on this computer; None for rows of
    /// other pages.
    pub(super) fn idle_power_applies(&self, key: &str) -> Option<bool> {
        // The battery tab is open, on a computer with a battery.
        let on_battery_tab = || {
            self.has_battery()
                && catalog::find("power.idleSource")
                    .is_some_and(|tabs| self.values.picked(tabs) == 1)
        };
        Some(match key {
            "power.idleSource" => self.has_battery(),
            "power.display" | "power.displayTimeout" | "power.suspend" | "power.suspendTimeout" => {
                !on_battery_tab()
            }
            "power.batteryDisplay"
            | "power.batteryDisplayTimeout"
            | "power.batterySuspend"
            | "power.batterySuspendTimeout" => on_battery_tab(),
            // Only where logind offers more than suspend, or one is set.
            "power.idleSleep" => {
                DEEPER_SLEEPS.load(Ordering::Relaxed) != 0
                    || self
                        .kept("power.idleSleep")
                        .is_some_and(|value| value != "suspend")
            }
            _ => return None,
        })
    }

    /// The on-battery toggles, which follow their plugged-in ones until set.
    pub(super) fn idle_power_on(&self, key: &str) -> Option<bool> {
        let (battery, plugged, start) = match key {
            "power.batteryDisplay" => (BATTERY_DISPLAY_ON, "power.idleDpmsEnabled", true),
            "power.batterySuspend" => (BATTERY_SUSPEND_ON, "power.idleSuspendEnabled", false),
            _ => return None,
        };
        Some(
            self.kept(battery)
                .or_else(|| self.kept(plugged))
                .and_then(Value::as_bool)
                .unwrap_or(start),
        )
    }

    pub(super) fn idle_power_flip(&mut self, item: &'static Item, cx: &mut Context<Self>) -> bool {
        let Some(on) = self.idle_power_on(item.key) else {
            return false;
        };
        let path = if item.key == "power.batteryDisplay" {
            BATTERY_DISPLAY_ON
        } else {
            BATTERY_SUSPEND_ON
        };
        self.change(
            item.title,
            move |document| denial::put(document, path, json!(!on)),
            cx,
        );
        true
    }

    pub(super) fn idle_power_value(&self, key: &str) -> Option<SharedString> {
        if let Some(timer) = timer_for(key) {
            let value = self
                .denial
                .document
                .as_ref()
                .map_or(timer.1, |doc| seconds(doc, timer));
            return Some(screen_off(Some(value)));
        }
        let (path, default, choices) = choice_for(key)?;
        let value = self.kept(path).and_then(Value::as_str).unwrap_or(default);
        choices
            .iter()
            .find(|(word, _)| *word == value)
            .map(|(_, label)| (*label).into())
    }

    pub(super) fn choose_idle_power(&mut self, item: &'static Item, cx: &mut Context<Self>) {
        let Some(document) = self.denial.document.as_ref() else {
            return self.note("Denial does not answer", cx);
        };
        if let Some(timer) = timer_for(item.key) {
            let current = seconds(document, timer);
            let choices = timer_choices(timer, current);
            let picked = choices
                .iter()
                .position(|&value| value == current)
                .unwrap_or(choices.len());
            self.show(
                Dialog::Pick {
                    title: item.title.into(),
                    options: choices
                        .iter()
                        .map(|&value| screen_off(Some(value)))
                        .collect(),
                    picked,
                    pick: Rc::new(move |this, index, _, cx| {
                        let value = choices[index];
                        this.change(
                            item.title,
                            move |document| denial::put(document, timer.0, json!(value)),
                            cx,
                        );
                    }),
                },
                cx,
            );
            return;
        }
        let Some((path, default, choices)) = choice_for(item.key) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let available: Vec<_> = if choices == MODES {
                let modes = cx
                    .background_spawn(async {
                        std::fs::read_to_string("/sys/power/mem_sleep").unwrap_or_default()
                    })
                    .await;
                choices
                    .iter()
                    .copied()
                    .filter(|(word, _)| {
                        *word == "systemDefault"
                            || modes
                                .split_whitespace()
                                .any(|mode| mode.trim_matches(['[', ']']) == *word)
                    })
                    .collect()
            } else {
                probe_sleeps().await;
                choices
                    .iter()
                    .copied()
                    .filter(|(word, _)| offered(word))
                    .collect()
            };
            let _ = this.update(cx, |view, cx| {
                if !view.screen.is_page("power") || view.dialog.is_some() {
                    return;
                }
                let current = view.kept(path).and_then(Value::as_str).unwrap_or(default);
                let picked = available
                    .iter()
                    .position(|(word, _)| *word == current)
                    .unwrap_or(available.len());
                view.show(
                    Dialog::Pick {
                        title: item.title.into(),
                        options: available.iter().map(|(_, label)| (*label).into()).collect(),
                        picked,
                        pick: Rc::new(move |this, index, _, cx| {
                            let value = available[index].0;
                            this.change(
                                item.title,
                                move |document| denial::put(document, path, json!(value)),
                                cx,
                            );
                        }),
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    pub(super) fn reset_idle_power(&mut self, cx: &mut Context<Self>) {
        self.change(
            "Power preferences",
            |document| {
                for (path, default) in [LOCK, DISPLAY, SUSPEND] {
                    denial::put(document, path, json!(default));
                }
                for (path, default) in [
                    ("power.idleLockEnabled", true),
                    ("power.idleDpmsEnabled", true),
                    ("power.idleSuspendEnabled", false),
                ] {
                    denial::put(document, path, json!(default));
                }
                for (path, default) in [
                    ("power.powerButtonAction", "dpms"),
                    ("power.powerButtonLongPressAction", "powerMenu"),
                    ("power.suspendMode", "deep"),
                    ("power.idleSleep", "suspend"),
                ] {
                    denial::put(document, path, json!(default));
                }
                denial::put(document, "power.onBattery", json!({}));
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_timer_stands_alone() {
        // The tablet's owner: the screen off after 30 min, sleep 5 min after it.
        let document = json!({"power": {
            "idleLockTimeoutSeconds": 5400,
            "idleDpmsTimeoutSeconds": 1800,
            "idleSuspendAfterScreenOffSeconds": 300,
            "idleSuspendTimeoutSeconds": 1800,
        }});
        assert_eq!(seconds(&document, SUSPEND), 300);
        assert_eq!(seconds(&document, DISPLAY), 1800);
        assert_eq!(seconds(&document, LOCK), 5400);
    }

    #[test]
    fn sleep_after_the_screen_turns_off_reads_its_own_key() {
        // The key of an older Denial does not count; the default is a quarter hour.
        let document = json!({"power": {"idleSuspendTimeoutSeconds": 300}});
        assert_eq!(seconds(&document, SUSPEND), 900);
        assert_eq!(SUSPEND.0, "power.idleSuspendAfterScreenOffSeconds");
        // Within half a minute and two hours.
        let document = json!({"power": {"idleSuspendAfterScreenOffSeconds": 5}});
        assert_eq!(seconds(&document, SUSPEND), MIN);
        let document = json!({"power": {"idleSuspendAfterScreenOffSeconds": 99999}});
        assert_eq!(seconds(&document, SUSPEND), MAX);
    }

    #[test]
    fn sleep_offers_a_minute_to_two_hours_whatever_the_display_timeout() {
        let choices = timer_choices(SUSPEND, 300);
        assert_eq!(choices.first(), Some(&60));
        assert_eq!(choices.last(), Some(&MAX));
        assert!(choices.contains(&300));
        // A value set elsewhere stays on offer.
        assert!(timer_choices(SUSPEND, 45).contains(&45));
        // The display and lock timers still start at half a minute.
        assert_eq!(timer_choices(DISPLAY, 1800).first(), Some(&MIN));
        assert_eq!(timer_choices(LOCK, 960).last(), Some(&MAX));
    }

    #[test]
    fn the_power_button_turns_the_screen_off_by_default() {
        let (path, default, choices) = choice_for("power.press").unwrap();
        assert_eq!(path, "power.powerButtonAction");
        assert_eq!(default, "dpms");
        assert!(choices.iter().any(|(word, _)| *word == default));
    }
}
