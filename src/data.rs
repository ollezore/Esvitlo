//! Графіки: моделі, парсери джерел і розрахунок статусу.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate, NaiveDateTime};

pub const SLOTS: usize = 48;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    On,
    Off,
    Maybe,
}

impl Slot {
    pub fn code(self) -> i32 {
        match self {
            Slot::On => 0,
            Slot::Off => 1,
            Slot::Maybe => 2,
        }
    }
}

/// Неперервний відрізок однакового стану: слоти [start, end), слот = 30 хв.
#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub start: usize,
    pub end: usize,
    pub kind: Slot,
}

pub fn runs(slots: &[Slot]) -> Vec<Run> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..=slots.len() {
        if i == slots.len() || slots[i] != slots[start] {
            out.push(Run { start, end: i, kind: slots[start] });
            start = i;
        }
    }
    out
}

/// Час слоту; слоти 48+ — це вже завтра.
pub fn slot_time(slot: usize) -> String {
    if slot == SLOTS || slot == 2 * SLOTS {
        return "24:00".into();
    }
    let s = slot % SLOTS;
    format!("{:02}:{:02}", s / 2, (s % 2) * 30)
}

#[derive(Clone, Debug)]
pub struct Region {
    pub id: String,
    pub name: String,
    pub emergency: bool,
    /// "станом на HH:mm" (тільки для сайту обленерго)
    pub actual_at: String,
    /// група -> дата -> 48 слотів
    pub groups: BTreeMap<String, BTreeMap<NaiveDate, Vec<Slot>>>,
}

impl Region {
    pub fn group_ids(&self) -> Vec<String> {
        let mut v: Vec<String> = self.groups.keys().cloned().collect();
        v.sort_by(|a, b| cmp_group(a, b));
        v
    }

    pub fn day(&self, group: &str, date: NaiveDate) -> Option<&Vec<Slot>> {
        self.groups.get(group)?.get(&date).filter(|d| d.len() == SLOTS)
    }
}

/// "1.2" < "2.1" < "10.1" — за числами, а не як рядки.
pub fn cmp_group(a: &str, b: &str) -> Ordering {
    let pa: Vec<i64> = a.split('.').map(|x| x.parse().unwrap_or(-1)).collect();
    let pb: Vec<i64> = b.split('.').map(|x| x.parse().unwrap_or(-1)).collect();
    pa.cmp(&pb).then_with(|| a.cmp(b))
}

pub const CHERNIVTSI_ID: &str = "chernivtsi-oe";
pub const CHERNIVTSI_NAME: &str = "Чернівецька область";
pub const CHERNIVTSI_URL: &str = "https://oblenergo.cv.ua/shutdowns/";
/// Агрегатор графіків ДТЕК / YASNO / обленерго (github.com/chaichuk/UA-power-outages-monitor), оновлюється кожні 5 хв.
pub const AGGREGATOR_URL: &str =
    "https://raw.githubusercontent.com/chaichuk/UA-power-outages-monitor/main/artifacts/last-message.json";
pub const AGGREGATOR_SITE: &str = "https://github.com/chaichuk/UA-power-outages-monitor";

/// Хто постачає графік — показуємо в списку областей.
pub fn source_hint(id: &str) -> &'static str {
    match source_of(id) {
        "ДТЕК" => "Графік ДТЕК",
        "YASNO" => "Графік YASNO",
        "Обленерго · напряму" => "Напряму з oblenergo.cv.ua · є «можливо заживлені»",
        _ => "Графік обленерго",
    }
}

pub fn source_of(id: &str) -> &'static str {
    match id {
        CHERNIVTSI_ID => "Обленерго · напряму",
        "kiivska-oblast" | "odeska-oblast" | "dnipropetrovska-oblast" => "ДТЕК",
        "kyiv" | "dnipro-dnem" | "dnipro-cek" => "YASNO",
        _ => "Обленерго",
    }
}

pub fn is_city(r: &Region) -> bool {
    r.name.starts_with("м. ") || r.name == "Київ"
}

// ---------- Чернівціобленерго: HTML сторінки ----------

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let j = s[i..].find(end)? + i;
    Some(&s[i..j])
}

pub fn parse_chernivtsi(html: &str) -> Result<Region, String> {
    // дата: <div id="gsv_t" ...> <div> <b>10.12.2026</b>
    let date = between(html, "id=\"gsv_t\"", "</b>")
        .and_then(|s| s.rsplit("<b>").next())
        .and_then(|d| NaiveDate::parse_from_str(d.trim(), "%d.%m.%Y").ok())
        .ok_or("не знайдено дату графіка на сайті обленерго")?;
    let actual_at = between(html, "станом на <b>", "</b>").unwrap_or("").trim().to_string();

    let mut groups = BTreeMap::new();
    let mut rest = html;
    while let Some(i) = rest.find("<div id=\"inf") {
        rest = &rest[i + 12..];
        let id: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Some(body_start) = rest.find('>') else { break };
        let Some(body_end) = rest.find("</div>") else { break };
        let body = &rest[body_start + 1..body_end];
        let mut slots = Vec::with_capacity(SLOTS);
        for (n, _) in body.match_indices('<') {
            match body.as_bytes().get(n + 1) {
                Some(b'u') => slots.push(Slot::On),
                Some(b'o') => slots.push(Slot::Off),
                Some(b's') => slots.push(Slot::Maybe),
                _ => {}
            }
        }
        // кожен тег рахується двічі не буде: закриваючі теги починаються з '/'
        if !id.is_empty() && slots.len() == SLOTS && !groups.contains_key(&id) {
            groups.insert(id, BTreeMap::from([(date, slots)]));
        }
        rest = &rest[body_end..];
    }
    if groups.is_empty() {
        return Err("не вдалося розібрати графік на сайті обленерго".into());
    }
    Ok(Region {
        id: CHERNIVTSI_ID.into(),
        name: CHERNIVTSI_NAME.into(),
        emergency: false,
        actual_at,
        groups,
    })
}

// ---------- Агрегатор ----------

pub fn parse_aggregator(json: &str) -> Result<Vec<Region>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("агрегатор: {e}"))?;
    let mut out = Vec::new();
    for reg in v["regions"].as_array().ok_or("агрегатор: немає regions")? {
        let id = reg["cpu"].as_str().unwrap_or("").to_string();
        let mut name = reg["name_ua"].as_str().unwrap_or(&id).to_string();
        if name == "Полтавська" {
            name = "Полтавська область".into();
        }
        let mut groups = BTreeMap::new();
        if let Some(sched) = reg["schedule"].as_object() {
            for (g, days) in sched {
                let mut dm = BTreeMap::new();
                for (d, slots) in days.as_object().into_iter().flatten() {
                    let Ok(date) = NaiveDate::parse_from_str(d, "%Y-%m-%d") else { continue };
                    let mut arr = vec![Slot::On; SLOTS];
                    for (t, val) in slots.as_object().into_iter().flatten() {
                        let mut p = t.split(':');
                        let (Some(Ok(h)), Some(Ok(m))) =
                            (p.next().map(str::parse::<usize>), p.next().map(str::parse::<usize>))
                        else {
                            continue;
                        };
                        let idx = h * 2 + usize::from(m >= 30);
                        if idx < SLOTS {
                            arr[idx] = match val.as_i64() {
                                Some(2) => Slot::Off,
                                Some(3) => Slot::Maybe,
                                _ => Slot::On,
                            };
                        }
                    }
                    dm.insert(date, arr);
                }
                groups.insert(g.clone(), dm);
            }
        }
        if !id.is_empty() && !groups.is_empty() {
            out.push(Region { id, name, emergency: reg["emergency"].as_bool().unwrap_or(false), actual_at: String::new(), groups });
        }
    }
    if out.is_empty() {
        return Err("агрегатор: порожні дані".into());
    }
    Ok(out)
}

// ---------- Статус ----------

#[derive(Default, Clone, Debug)]
pub struct Status {
    pub now: Option<Slot>,
    pub badge: String,
    pub caption: String,
    pub headline: String,
    pub sub: String,
    pub tooltip: String,
    pub next_off_at: Option<NaiveDateTime>,
    pub power_back_at: Option<NaiveDateTime>,
}

pub fn span(d: Duration) -> String {
    let mins = ((d.num_seconds() as f64) / 60.0).ceil().max(1.0) as i64;
    let (h, m) = (mins / 60, mins % 60);
    match (h, m) {
        (0, m) => format!("{m} хв"),
        (h, 0) => format!("{h} год"),
        (h, m) => format!("{h} год {m} хв"),
    }
}

/// `slots` — 48 слотів сьогодні, або 96 якщо відомо й завтра.
pub fn compute(slots: &[Slot], now: NaiveDateTime) -> Status {
    let day = now.date().and_hms_opt(0, 0, 0).unwrap();
    let runs = runs(slots);
    let cur = (((now - day).num_minutes() / 30) as usize).min(SLOTS - 1);
    let at = |slot: usize| day + Duration::minutes(slot as i64 * 30);
    let when = |slot: usize| {
        if slot > SLOTS || (slot == SLOTS && slots.len() > SLOTS) {
            format!("завтра о {}", slot_time(slot))
        } else {
            format!("о {}", slot_time(slot))
        }
    };
    let idx = runs.iter().position(|r| cur >= r.start && cur < r.end).unwrap_or(0);
    let r = runs[idx];
    let mut st = Status { now: Some(slots[cur]), ..Default::default() };
    st.badge = match slots[cur] {
        Slot::Off => "Відключення",
        Slot::Maybe => "Можливо є світло",
        Slot::On => "Є світло",
    }
    .into();

    if slots[cur] == Slot::Off {
        let unknown_end = r.end == slots.len() && slots.len() == SLOTS;
        st.caption = "триває".into();
        st.headline = format!("{} – {}", slot_time(r.start), slot_time(r.end));
        let left = at(r.end) - now;
        st.sub = match runs.get(idx + 1) {
            Some(n) if n.kind == Slot::Maybe => {
                format!("Потім {} – {} · можливе заживлення", slot_time(n.start), slot_time(n.end))
            }
            _ => format!("Світло через {}{}", span(left), if unknown_end { " (якщо завтра без відключень)" } else { "" }),
        };
        st.tooltip = format!("Світло {} · через {}", when(r.end), span(left));
        st.power_back_at = Some(at(r.end));
    } else {
        st.caption = "Наступне відключення".into();
        if let Some(off) = runs.iter().find(|x| x.kind == Slot::Off && x.start > cur) {
            if off.start >= SLOTS {
                st.caption = "Наступне відключення · завтра".into();
            }
            st.next_off_at = Some(at(off.start));
            st.headline = format!("{} – {}", slot_time(off.start), slot_time(off.end));
            st.sub = format!("Через {}", span(at(off.start) - now));
            st.tooltip = format!("Відключення {} · через {}", when(off.start), span(at(off.start) - now));
        } else if slots.len() > SLOTS {
            st.headline = "Не заплановано".into();
            st.sub = "Сьогодні й завтра за графіком світло є".into();
            st.tooltip = "До кінця завтра без відключень".into();
        } else {
            st.headline = "Сьогодні вже немає".into();
            st.sub = "До кінця доби за графіком світло є".into();
            st.tooltip = "Сьогодні більше без відключень".into();
        }
    }
    st
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chernivtsi_parses() {
        let cell = |c: &str| match c {
            "v" => "<o>в</o>",
            "m" => "<s>мз</s>",
            _ => "<u>з</u>",
        };
        let row: String = (0..48).map(|i| cell(if (12..16).contains(&i) { "v" } else if i == 16 { "m" } else { "z" })).collect();
        let html = format!(
            "<div id=\"gsv_t\" class=\"x\">\n<div>\n<b>10.12.2026</b></div></div>станом на <b>20:30</b>\
             <div id=\"inf1\" data-id=\"1\">{row}</div><div id=\"inf2\" data-id=\"2\">{row}</div>"
        );
        let r = parse_chernivtsi(&html).unwrap();
        assert_eq!(r.actual_at, "20:30");
        let d = r.day("1", NaiveDate::from_ymd_opt(2026, 12, 10).unwrap()).unwrap();
        assert_eq!(d[12], Slot::Off);
        assert_eq!(d[16], Slot::Maybe);
        assert_eq!(d[0], Slot::On);
        assert_eq!(r.group_ids(), vec!["1", "2"]);
    }

    #[test]
    fn status_next_off() {
        let mut s = vec![Slot::On; 48];
        for x in &mut s[38..42] {
            *x = Slot::Off;
        }
        let now = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap().and_hms_opt(17, 32, 0).unwrap();
        let st = compute(&s, now);
        assert_eq!(st.headline, "19:00 – 21:00");
        assert_eq!(st.sub, "Через 1 год 28 хв");
    }

    #[test]
    fn groups_sort_numerically() {
        let mut v = vec!["10.1", "2.1", "1.2", "1.1"];
        v.sort_by(|a, b| cmp_group(a, b));
        assert_eq!(v, vec!["1.1", "1.2", "2.1", "10.1"]);
    }
}

