use battery::units::{energy::watt_hour, power::watt, ratio::percent, thermodynamic_temperature::degree_celsius, time::second};
use serde_json::{json, Value};

thread_local! {
    static MANAGER: Option<battery::Manager> = battery::Manager::new().ok();
}

/// Read battery info via the `battery` crate (IOKit power sources).
pub fn read_battery() -> Value {
    let out = MANAGER.with(|mgr| {
        let Some(mgr) = mgr else { return None };
        let batteries = mgr.batteries().ok()?;
        let mut first: Option<Value> = None;
        for b in batteries {
            let mut b = match b {
                Ok(b) => b,
                Err(_) => continue,
            };
            let _ = mgr.refresh(&mut b);
            let soc = b.state_of_charge().get::<percent>();
            let state = match b.state() {
                battery::State::Charging => "charging",
                battery::State::Discharging => "discharging",
                battery::State::Full => "full",
                battery::State::Empty => "empty",
                _ => "unknown",
            };
            let full = b.energy_full().get::<watt_hour>();
            let design = b.energy_full_design().get::<watt_hour>();
            let health = if design > 0.0 { full / design * 100.0 } else { 0.0 };
            first = Some(json!({
                "present": true,
                "percent": (soc * 10.0).round() / 10.0,
                "state": state,
                "cycleCount": b.cycle_count(),
                "healthPercent": (health * 10.0).round() / 10.0,
                "temperature": b.temperature().map(|t| (t.get::<degree_celsius>() * 10.0).round() / 10.0),
                "timeToEmptyMin": b.time_to_empty().map(|t| (t.get::<second>() / 60.0).round() as i64),
                "timeToFullMin": b.time_to_full().map(|t| (t.get::<second>() / 60.0).round() as i64),
                "energyWh": (b.energy().get::<watt_hour>() * 100.0).round() / 100.0,
                "powerW": (b.energy_rate().get::<watt>() * 100.0).round() / 100.0,
            }));
        }
        first
    });
    out.unwrap_or(json!({ "present": false }))
}
