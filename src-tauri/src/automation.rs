//! Automation rules: when a trigger fires, run an action. Rules run while NEXUS
//! is open (including minimised to the tray). Every run is logged.

use crate::db::{now, Db};
use chrono::{Datelike, Local, NaiveTime, TimeZone, Timelike};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    Interval { minutes: u32 },
    Daily { time: String, #[serde(default)] days: Vec<u8> },
    Startup,
    BatteryBelow { percent: u8 },
    CpuAbove { percent: u8, minutes: u32 },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Act {
    RunAction { action_id: String },
    Notify { title: String, body: String },
    Command { command: String, #[serde(default)] notify_output: bool },
    AiPrompt { provider: String, #[serde(default)] model: String, prompt: String },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub trigger: Trigger,
    pub action: Act,
    #[serde(default)]
    pub last_run: Option<i64>,
}

#[derive(Serialize, Clone, Debug)]
pub struct LogEntry {
    pub id: i64,
    pub automation_id: String,
    pub name: String,
    pub at: i64,
    pub ok: bool,
    pub message: String,
}

pub fn list(db: &Db) -> Vec<Rule> {
    let conn = db.conn();
    let mut st = conn.prepare("SELECT id,name,enabled,trigger,action,last_run FROM automations ORDER BY name COLLATE NOCASE").unwrap();
    st.query_map([], |r| {
        let t: String = r.get(3)?;
        let a: String = r.get(4)?;
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)? != 0, t, a, r.get::<_, Option<i64>>(5)?))
    })
    .map(|rows| {
        rows.flatten()
            .filter_map(|(id, name, enabled, t, a, last_run)| {
                Some(Rule { id, name, enabled, trigger: serde_json::from_str(&t).ok()?, action: serde_json::from_str(&a).ok()?, last_run })
            })
            .collect()
    })
    .unwrap_or_default()
}

pub fn validate(r: &Rule) -> Result<(), String> {
    if r.name.trim().is_empty() {
        return Err("Give the rule a name.".into());
    }
    match &r.trigger {
        Trigger::Interval { minutes } if *minutes == 0 => return Err("The interval must be at least 1 minute.".into()),
        Trigger::Daily { time, days } => {
            NaiveTime::parse_from_str(time, "%H:%M").map_err(|_| "Use a time like 09:30.")?;
            if days.iter().any(|d| *d > 6) {
                return Err("Bad day".into());
            }
        }
        Trigger::BatteryBelow { percent } if *percent == 0 || *percent > 100 => return Err("Battery level must be 1–100%.".into()),
        Trigger::CpuAbove { percent, minutes } if *percent == 0 || *percent > 100 || *minutes == 0 => {
            return Err("CPU level must be 1–100% for at least 1 minute.".into())
        }
        _ => {}
    }
    match &r.action {
        Act::RunAction { action_id } if action_id.is_empty() => Err("Pick an action.".into()),
        Act::Command { command, .. } if command.trim().is_empty() => Err("Enter a command.".into()),
        Act::AiPrompt { prompt, .. } if prompt.trim().is_empty() => Err("Enter a prompt.".into()),
        Act::Notify { title, .. } if title.trim().is_empty() => Err("Enter a notification title.".into()),
        _ => Ok(()),
    }
}

pub fn save(db: &Db, mut r: Rule) -> Result<Rule, String> {
    validate(&r)?;
    if r.id.is_empty() {
        r.id = uuid::Uuid::new_v4().to_string();
    }
    db.conn()
        .execute(
            "INSERT INTO automations(id,name,enabled,trigger,action) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, enabled=excluded.enabled, trigger=excluded.trigger, action=excluded.action",
            params![r.id, r.name.trim(), r.enabled as i64, serde_json::to_string(&r.trigger).unwrap(), serde_json::to_string(&r.action).unwrap()],
        )
        .map_err(|e| e.to_string())?;
    Ok(r)
}

pub fn delete(db: &Db, id: &str) -> Result<(), String> {
    db.conn().execute("DELETE FROM automations WHERE id=?1", [id]).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn log(db: &Db, limit: i64) -> Vec<LogEntry> {
    let conn = db.conn();
    let mut st = conn.prepare("SELECT id,automation_id,name,at,ok,message FROM automation_log ORDER BY id DESC LIMIT ?1").unwrap();
    st.query_map([limit], |r| {
        Ok(LogEntry { id: r.get(0)?, automation_id: r.get(1)?, name: r.get(2)?, at: r.get(3)?, ok: r.get::<_, i64>(4)? != 0, message: r.get(5)? })
    })
    .map(|r| r.flatten().collect())
    .unwrap_or_default()
}

pub fn clear_log(db: &Db) {
    let _ = db.conn().execute("DELETE FROM automation_log", []);
}

fn write_log(db: &Db, r: &Rule, ok: bool, msg: &str) {
    let c = db.conn();
    let _ = c.execute(
        "INSERT INTO automation_log(automation_id,name,at,ok,message) VALUES(?1,?2,?3,?4,?5)",
        params![r.id, r.name, now(), ok as i64, msg.chars().take(2000).collect::<String>()],
    );
    let _ = c.execute("UPDATE automations SET last_run=?2 WHERE id=?1", params![r.id, now()]);
    let _ = c.execute("DELETE FROM automation_log WHERE id NOT IN (SELECT id FROM automation_log ORDER BY id DESC LIMIT 500)", []);
}

/// The most recent time a daily rule was due, at or before `t`.
pub fn last_daily_due(t: chrono::DateTime<Local>, time: &str, days: &[u8]) -> Option<i64> {
    let hm = NaiveTime::parse_from_str(time, "%H:%M").ok()?;
    for back in 0..8 {
        let day = t.date_naive() - chrono::Days::new(back);
        let wd = day.weekday().num_days_from_monday() as u8; // 0 = Monday
        if !days.is_empty() && !days.contains(&wd) {
            continue;
        }
        let due = Local.from_local_datetime(&day.and_time(hm)).earliest()?;
        if due <= t {
            return Some(due.timestamp());
        }
    }
    None
}

#[derive(Default)]
pub struct EngineState {
    battery_armed: HashMap<String, bool>,
    cpu_high_since: Option<i64>,
    cpu_fired: HashMap<String, bool>,
}

/// Decide which rules should fire now.
pub fn due(rules: &[Rule], state: &mut EngineState, t: chrono::DateTime<Local>, battery: Option<(f32, bool)>, cpu: f32, startup: bool) -> Vec<Rule> {
    let ts = t.timestamp();
    if cpu >= 0.0 {
        state.cpu_high_since = if rules.iter().any(|r| matches!(r.trigger, Trigger::CpuAbove { percent, .. } if cpu >= percent as f32)) {
            state.cpu_high_since.or(Some(ts))
        } else {
            None
        };
    }
    let mut out = vec![];
    for r in rules.iter().filter(|r| r.enabled) {
        let fire = match &r.trigger {
            Trigger::Startup => startup,
            Trigger::Interval { minutes } => match r.last_run {
                Some(last) => ts - last >= *minutes as i64 * 60,
                None => true,
            },
            Trigger::Daily { time, days } => match last_daily_due(t, time, days) {
                // Only within 15 minutes of the due time, so a laptop that was off doesn't fire hours late.
                Some(due) => ts - due < 15 * 60 && r.last_run.map(|l| l < due).unwrap_or(true),
                None => false,
            },
            Trigger::BatteryBelow { percent } => match battery {
                Some((level, discharging)) => {
                    let armed = state.battery_armed.entry(r.id.clone()).or_insert(true);
                    if discharging && level <= *percent as f32 && *armed {
                        *armed = false;
                        true
                    } else {
                        if level > *percent as f32 + 2.0 || !discharging {
                            *armed = true;
                        }
                        false
                    }
                }
                None => false,
            },
            Trigger::CpuAbove { percent, minutes } => {
                let high = cpu >= *percent as f32;
                let fired = state.cpu_fired.entry(r.id.clone()).or_insert(false);
                if !high {
                    *fired = false;
                    false
                } else if !*fired && state.cpu_high_since.map(|s| ts - s >= *minutes as i64 * 60).unwrap_or(false) {
                    *fired = true;
                    true
                } else {
                    false
                }
            }
        };
        if fire {
            out.push(r.clone());
        }
    }
    out
}

pub async fn execute(db: &Db, r: &Rule) -> (bool, String) {
    let res: Result<String, String> = match &r.action {
        Act::RunAction { action_id } => crate::actions::run(db, action_id).map(|n| format!("Ran \"{n}\"")),
        Act::Notify { title, body } => crate::desktop::notify(title, body).await.map(|_| "Notification shown".into()),
        Act::Command { command, notify_output } => {
            let (ok, out) = crate::desktop::run_shell(command, 120).await;
            if *notify_output {
                let _ = crate::desktop::notify(&r.name, if out.is_empty() { "(no output)" } else { &out }).await;
            }
            if ok {
                Ok(if out.is_empty() { "Finished".into() } else { out })
            } else {
                Err(out)
            }
        }
        Act::AiPrompt { provider, model, prompt } => match crate::commands::complete_once(db, provider, model, prompt).await {
            Ok(text) => {
                let short: String = text.chars().take(400).collect();
                let _ = crate::desktop::notify(&r.name, &short).await;
                Ok(text)
            }
            Err(e) => Err(e),
        },
    };
    let (ok, msg) = match res {
        Ok(m) => (true, m),
        Err(e) => (false, e),
    };
    write_log(db, r, ok, &msg);
    (ok, msg)
}

pub fn start_engine(app: tauri::AppHandle, db: Db) {
    tauri::async_runtime::spawn(async move {
        let mut state = EngineState::default();
        let mut startup = true;
        loop {
            let rules = list(&db);
            if !rules.is_empty() {
                let needs_sys = rules.iter().any(|r| r.enabled && matches!(r.trigger, Trigger::BatteryBelow { .. } | Trigger::CpuAbove { .. }));
                let (battery, cpu) = if needs_sys {
                    let b = crate::sysmon::read_battery(std::path::Path::new("/sys/class/power_supply")).map(|b| (b.percent, b.status == "Discharging"));
                    let cpu = {
                        use tauri::Manager;
                        app.state::<crate::commands::AppState>().sysmon.cpu_now().unwrap_or(-1.0)
                    };
                    (b, cpu)
                } else {
                    (None, -1.0)
                };
                for r in due(&rules, &mut state, Local::now(), battery, cpu, startup) {
                    let db = db.clone();
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        execute(&db, &r).await;
                        use tauri::Emitter;
                        let _ = app.emit("automation-ran", r.id.clone());
                    });
                }
            }
            startup = false;
            // Align roughly to the start of each 20 s slot.
            let secs = 20 - (Local::now().second() % 20) as u64;
            tokio::time::sleep(std::time::Duration::from_secs(secs.max(1))).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(trigger: Trigger) -> Rule {
        Rule { id: "r".into(), name: "R".into(), enabled: true, trigger, action: Act::Notify { title: "t".into(), body: String::new() }, last_run: None }
    }

    #[test]
    fn daily_fires_once_in_window() {
        let t = Local.with_ymd_and_hms(2026, 12, 11, 9, 5, 0).unwrap();
        let mut r = rule(Trigger::Daily { time: "09:00".into(), days: vec![] });
        let mut s = EngineState::default();
        assert_eq!(due(&[r.clone()], &mut s, t, None, -1.0, false).len(), 1);
        r.last_run = Some(t.timestamp());
        assert_eq!(due(&[r.clone()], &mut s, t, None, -1.0, false).len(), 0);
        let late = Local.with_ymd_and_hms(2026, 12, 11, 11, 0, 0).unwrap();
        r.last_run = None;
        assert_eq!(due(&[r.clone()], &mut s, late, None, -1.0, false).len(), 0);
        // 2026-12-11 is a Friday (4); a Monday-only rule must not fire.
        let r2 = rule(Trigger::Daily { time: "09:00".into(), days: vec![0] });
        assert_eq!(due(&[r2], &mut s, t, None, -1.0, false).len(), 0);
    }

    #[test]
    fn battery_rearms() {
        let t = Local::now();
        let r = rule(Trigger::BatteryBelow { percent: 20 });
        let mut s = EngineState::default();
        assert_eq!(due(&[r.clone()], &mut s, t, Some((19.0, true)), -1.0, false).len(), 1);
        assert_eq!(due(&[r.clone()], &mut s, t, Some((18.0, true)), -1.0, false).len(), 0);
        assert_eq!(due(&[r.clone()], &mut s, t, Some((50.0, false)), -1.0, false).len(), 0);
        assert_eq!(due(&[r.clone()], &mut s, t, Some((19.0, true)), -1.0, false).len(), 1);
    }

    #[test]
    fn cpu_needs_duration() {
        let r = rule(Trigger::CpuAbove { percent: 90, minutes: 1 });
        let mut s = EngineState::default();
        let t0 = Local.with_ymd_and_hms(2026, 12, 11, 9, 0, 0).unwrap();
        assert!(due(&[r.clone()], &mut s, t0, None, 95.0, false).is_empty());
        let t1 = t0 + chrono::Duration::seconds(61);
        assert_eq!(due(&[r.clone()], &mut s, t1, None, 95.0, false).len(), 1);
        let t2 = t1 + chrono::Duration::seconds(20);
        assert!(due(&[r.clone()], &mut s, t2, None, 95.0, false).is_empty());
    }

    #[test]
    fn saves_and_validates() {
        let db = Db::open_in_memory().unwrap();
        let mut r = rule(Trigger::Interval { minutes: 0 });
        r.id.clear();
        assert!(save(&db, r.clone()).is_err());
        r.trigger = Trigger::Interval { minutes: 5 };
        let saved = save(&db, r).unwrap();
        assert_eq!(list(&db).len(), 1);
        write_log(&db, &saved, true, "ok");
        assert_eq!(log(&db, 10).len(), 1);
        assert!(list(&db)[0].last_run.is_some());
    }
}
