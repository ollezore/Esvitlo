#![windows_subsystem = "windows"]

mod common;
mod data;
mod settings;
#[cfg(windows)]
#[path = "win.rs"]
mod plat;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod plat;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::{NaiveDateTime, TimeZone};
use slint::{ComponentHandle, ModelRc, VecModel};

use data::{Region, Slot};
use settings::Settings;

slint::include_modules!();

// ---------- стан ----------

struct State {
    settings: Settings,
    data: HashMap<String, Region>,
    /// коли регіон востаннє успішно оновлено (київський час)
    fetched_at: HashMap<String, NaiveDateTime>,
    last_error: Option<String>,
    fetching: bool,
    last_fetch: Option<Instant>,
    last_agg_fetch: Option<Instant>,
    show_tomorrow: bool,
    last_slot: Option<Slot>,
    notified_pre: Option<NaiveDateTime>,
    last_hidden: Instant,
    started: Instant,
    promoted: bool,
    tray_key: String,
    settings_dirty: bool,
    /// вікно відкрите наведенням на іконку (ховається, коли курсор іде)
    hover_mode: bool,
    over_icon: bool,
    over_popup: bool,
    /// відкладене приховування після анімації
    hide_timer: slint::Timer,
    /// поточна (цільова) висота картки, лог. пікселі
    card_h: f32,
    region_gen: u32,
}

thread_local! {
    static CTX: RefCell<Option<(Rc<RefCell<State>>, slint::Weak<Popup>)>> = const { RefCell::new(None) };
}

fn with_ctx(f: impl FnOnce(&Rc<RefCell<State>>, &Popup)) {
    let ctx = CTX.with(|c| c.borrow().clone());
    if let Some((st, weak)) = ctx {
        if let Some(app) = weak.upgrade() {
            f(&st, &app);
        }
    }
}

pub fn kyiv_now() -> NaiveDateTime {
    chrono_tz::Europe::Kyiv.from_utc_datetime(&chrono::Utc::now().naive_utc()).naive_local()
}

impl State {
    fn region(&self) -> Option<&Region> {
        self.data.get(&self.settings.region)
    }

    /// Обрана група; якщо її немає в регіоні — перша доступна.
    fn group(&self) -> Option<String> {
        let r = self.region()?;
        match &self.settings.group_id {
            Some(g) if r.groups.contains_key(g) => Some(g.clone()),
            _ => r.group_ids().into_iter().next(),
        }
    }

    /// Слоти сьогодні (+ завтра, якщо графік уже є).
    fn slots(&self, now: NaiveDateTime) -> Option<(Vec<Slot>, Option<Vec<Slot>>)> {
        let r = self.region()?;
        let g = self.group()?;
        let today = r.day(&g, now.date())?.clone();
        let tomorrow = now.date().succ_opt().and_then(|d| r.day(&g, d)).cloned();
        Some((today, tomorrow))
    }

    fn region_name(&self) -> String {
        if let Some(r) = self.region() {
            return r.name.clone();
        }
        if self.settings.region == data::CHERNIVTSI_ID { data::CHERNIVTSI_NAME.into() } else { self.settings.region.clone() }
    }
}

// ---------- мережа ----------

struct FetchResult {
    region: String,
    chernivtsi: Option<Result<String, String>>,
    aggregator: Option<Result<String, String>>,
}

use plat::http_get;

fn refresh(force: bool) {
    with_ctx(|st, _| {
        let mut s = st.borrow_mut();
        if s.fetching {
            return;
        }
        s.fetching = true;
        s.last_fetch = Some(Instant::now());
        let region = s.settings.region.clone();
        let cv = region == data::CHERNIVTSI_ID;
        // агрегатор потрібен і для списку регіонів, тож для Чернівців оновлюємо його рідше
        let need_agg = !cv || force || s.last_agg_fetch.is_none_or(|t| t.elapsed() > Duration::from_secs(3600));
        std::thread::spawn(move || {
            let res = FetchResult {
                chernivtsi: cv.then(|| http_get(data::CHERNIVTSI_URL)),
                aggregator: need_agg.then(|| {
                    let bust = chrono::Utc::now().timestamp() / 60; // raw.githubusercontent кешує файл
                    http_get(&format!("{}?t={bust}", data::AGGREGATOR_URL))
                }),
                region,
            };
            let _ = slint::invoke_from_event_loop(move || apply_fetch(res));
        });
    });
}

fn apply_fetch(res: FetchResult) {
    with_ctx(|st, app| {
        {
            let mut s = st.borrow_mut();
            s.fetching = false;
            let now = kyiv_now();
            let mut error = None;
            if let Some(r) = res.chernivtsi {
                match r.and_then(|html| data::parse_chernivtsi(&html).map(|reg| (html, reg))) {
                    Ok((html, reg)) => {
                        settings::write_cache("chernivtsi.html", &html);
                        s.fetched_at.insert(reg.id.clone(), now);
                        s.data.insert(reg.id.clone(), reg);
                    }
                    Err(e) => error = Some(e),
                }
            }
            if let Some(r) = res.aggregator {
                match r.and_then(|json| data::parse_aggregator(&json).map(|regs| (json, regs))) {
                    Ok((json, regs)) => {
                        settings::write_cache("aggregator.json", &json);
                        s.last_agg_fetch = Some(Instant::now());
                        for reg in regs {
                            s.fetched_at.insert(reg.id.clone(), now);
                            s.data.insert(reg.id.clone(), reg);
                        }
                    }
                    // для Чернівців агрегатор потрібен лише для списку областей
                    Err(e) if res.region != data::CHERNIVTSI_ID => error = Some(e),
                    Err(_) => {}
                }
            }
            s.last_error = error;
        }
        update_tray(st);
        if app.window().is_visible() {
            render(st, app);
        }
    });
}

// ---------- відображення ----------

fn render(st: &Rc<RefCell<State>>, app: &Popup) {
    let mut s = st.borrow_mut();
    let now = kyiv_now();
    app.set_region_name(s.region_name().replace(" область", " обл.").into());
    app.set_group_name(s.group().unwrap_or_else(|| "—".into()).into());
    app.set_pinned(s.settings.pinned);
    app.set_now_text(format!("Зараз {}", now.format("%H:%M")).into());

    let region = s.region().cloned();
    let upd = match (&region, s.fetched_at.get(&s.settings.region)) {
        (Some(r), _) if !r.actual_at.is_empty() => format!(" · оновлено {}", r.actual_at),
        (Some(_), Some(t)) => format!(" · оновлено {}", t.format("%H:%M")),
        (Some(_), None) => " · з кешу".into(),
        _ => String::new(),
    };
    app.set_foot_text(format!("Київський час{upd}").into());

    let mut warn = Vec::new();
    if region.as_ref().is_some_and(|r| r.emergency) {
        warn.push("Діють аварійні відключення — графік може не виконуватись".to_string());
    }
    if let (Some(e), Some(_)) = (&s.last_error, &region) {
        warn.push(format!("Не вдалося оновити ({e}), показую збережений графік"));
    }
    app.set_warn(warn.join("\n").into());

    let slots = s.slots(now);
    let has_tomorrow = slots.as_ref().is_some_and(|(_, t)| t.is_some());
    if !has_tomorrow {
        s.show_tomorrow = false;
    }
    app.set_has_tomorrow(has_tomorrow);
    app.set_day_label(
        if !has_tomorrow {
            "Сьогодні".to_string()
        } else if s.show_tomorrow {
            format!("‹ Завтра, {}", (now.date() + chrono::Days::new(1)).format("%d.%m"))
        } else {
            "Сьогодні · завтра ›".to_string()
        }
        .into(),
    );

    let Some((today, tomorrow)) = slots else {
        app.set_badge(if region.is_none() && s.last_error.is_none() { "Завантаження…" } else { "Немає даних" }.into());
        app.set_badge_kind(3);
        app.set_caption("".into());
        app.set_headline("--:-- – --:--".into());
        app.set_sub(
            match (&region, &s.last_error) {
                (None, Some(e)) => e.clone(),
                (None, None) => "Отримую графік…".into(),
                _ => "Графіка на сьогодні для цієї групи ще не опубліковано".into(),
            }
            .into(),
        );
        app.set_segments(ModelRc::default());
        app.set_show_now(false);
        return;
    };

    let mut both = today.clone();
    if let Some(t) = &tomorrow {
        both.extend_from_slice(t);
    }
    let status = data::compute(&both, now);
    app.set_badge(status.badge.into());
    app.set_badge_kind(status.now.map_or(3, Slot::code));
    app.set_caption(status.caption.into());
    app.set_headline(status.headline.into());
    app.set_sub(status.sub.into());

    let shown = if s.show_tomorrow { tomorrow.unwrap_or(today) } else { today };
    let segs: Vec<Seg> = data::runs(&shown)
        .into_iter()
        .map(|r| {
            let kind = match r.kind {
                Slot::Off => "Відключення",
                Slot::Maybe => "Можливе заживлення",
                Slot::On => "Живлення",
            };
            Seg {
                start: r.start as i32,
                end: r.end as i32,
                kind: r.kind.code(),
                label: format!("{}–{} · {kind}", data::slot_time(r.start), data::slot_time(r.end)).into(),
            }
        })
        .collect();
    app.set_segments(ModelRc::new(VecModel::from(segs)));
    app.set_show_now(!s.show_tomorrow);
    let mins = (now - now.date().and_hms_opt(0, 0, 0).unwrap()).num_seconds() as f32 / 60.0;
    app.set_now_frac(mins / (24.0 * 60.0));
}

fn fill_regions(st: &Rc<RefCell<State>>, app: &Popup, filter: &str) {
    let s = st.borrow();
    let f = filter.trim().to_lowercase();
    let mut list: Vec<&Region> = s.data.values().collect();
    let has_cv = s.data.contains_key(data::CHERNIVTSI_ID);
    list.sort_by(|a, b| a.name.cmp(&b.name));
    let matches = |name: &str| f.is_empty() || name.to_lowercase().contains(&f);
    let item = |id: &str, name: &str| RegionItem {
        id: id.into(),
        name: name.into(),
        source: data::source_hint(id).into(),
        kind: match data::source_of(id) {
            "ДТЕК" => 1,
            "YASNO" => 2,
            _ => 0,
        },
        selected: id == s.settings.region,
        header: false,
    };
    let header = |t: &str| RegionItem { id: "".into(), name: t.into(), header: true, ..Default::default() };

    let cities: Vec<RegionItem> = list.iter().filter(|r| data::is_city(r) && matches(&r.name)).map(|r| item(&r.id, &r.name)).collect();
    let mut oblasts: Vec<RegionItem> =
        list.iter().filter(|r| !data::is_city(r) && matches(&r.name)).map(|r| item(&r.id, &r.name)).collect();
    if !has_cv && matches(data::CHERNIVTSI_NAME) {
        oblasts.push(item(data::CHERNIVTSI_ID, data::CHERNIVTSI_NAME));
        oblasts.sort_by(|a, b| a.name.cmp(&b.name));
    }
    let mut out = Vec::new();
    if !cities.is_empty() {
        out.push(header("МІСТА"));
        out.extend(cities);
    }
    if !oblasts.is_empty() {
        out.push(header("ОБЛАСТІ"));
        out.extend(oblasts);
    }
    if s.data.len() <= 1 && f.is_empty() {
        out.push(header("СПИСОК ОБЛАСТЕЙ ЩЕ ЗАВАНТАЖУЄТЬСЯ…"));
    }
    app.set_regions(ModelRc::new(VecModel::from(out)));
}

fn fill_groups(st: &Rc<RefCell<State>>, app: &Popup) {
    let s = st.borrow();
    let cur = s.group();
    let items: Vec<GroupItem> = s
        .region()
        .map(|r| r.group_ids())
        .unwrap_or_default()
        .into_iter()
        .map(|g| GroupItem { selected: Some(&g) == cur.as_ref(), id: g.into() })
        .collect();
    app.set_groups(ModelRc::new(VecModel::from(items)));
}

fn load_settings_ui(st: &Rc<RefCell<State>>, app: &Popup) {
    let s = st.borrow();
    app.set_notify(s.settings.notify);
    app.set_notify_minutes(s.settings.notify_minutes as i32);
    app.set_notify_at_start(s.settings.notify_at_start);
    app.set_notify_power_back(s.settings.notify_power_back);
    app.set_on_taskbar(s.settings.show_on_taskbar);
    app.set_autostart(plat::autostart());
    app.set_hover_open(s.settings.hover_open);
    app.set_source_name(
        if s.settings.region == data::CHERNIVTSI_ID { "oblenergo.cv.ua" } else { "агрегатор ДТЕК / YASNO / обленерго" }.into(),
    );
}

// ---------- трей і сповіщення ----------

fn update_tray(st: &Rc<RefCell<State>>) {
    let mut s = st.borrow_mut();
    let now = kyiv_now();
    let group = s.group().unwrap_or_default();
    let (color, tip) = match s.slots(now) {
        None => (
            plat::GRAY,
            match (&s.last_error, s.region()) {
                (Some(e), None) => e.clone(),
                (None, None) => "завантаження…".into(),
                _ => "графіка на сьогодні ще немає".into(),
            },
        ),
        Some((today, tomorrow)) => {
            let mut both = today;
            if let Some(t) = tomorrow {
                both.extend(t);
            }
            let stt = data::compute(&both, now);
            let cur = stt.now.unwrap_or(Slot::On);
            let set = s.settings.clone();
            if let Some(prev) = s.last_slot {
                if prev != cur {
                    if cur == Slot::Off && set.notify_at_start {
                        plat::notify("Відключення за графіком", &format!("{} · група {group}", stt.headline));
                    } else if prev == Slot::Off && cur != Slot::Off && set.notify_power_back {
                        plat::notify("За графіком світло має бути", &format!("Група {group} · {}", s.region_name()));
                    }
                }
            }
            if let Some(at) = stt.next_off_at {
                let left = at - now;
                if set.notify
                    && s.notified_pre != Some(at)
                    && left > chrono::Duration::zero()
                    && left <= chrono::Duration::minutes(set.notify_minutes as i64)
                {
                    s.notified_pre = Some(at);
                    plat::notify(
                        &format!("Відключення через {}", data::span(left)),
                        &format!("{} · група {group}. Збережіть роботу й зарядіть пристрої.", stt.headline),
                    );
                }
            }
            s.last_slot = Some(cur);
            let color = match cur {
                Slot::Off => plat::RED,
                Slot::Maybe => plat::AMBER,
                Slot::On => plat::GREEN,
            };
            (color, stt.tooltip)
        }
    };
    let text = format!("Гр. {group} · {tip}");
    if text != s.tray_key {
        s.tray_key = text.clone();
        plat::set_tray(color, &text);
    }
}

fn try_promote(st: &Rc<RefCell<State>>) {
    let mut s = st.borrow_mut();
    if s.settings.show_on_taskbar && !s.promoted && s.started.elapsed() < Duration::from_secs(180) {
        s.promoted = plat::set_taskbar_promoted(true);
    }
}

// ---------- вікно ----------

type WinitWindow = slint::winit_030::winit::window::Window;

/// Виконати щось із вікном winit (None — вікно ще не створене).
fn with_win<R>(app: &Popup, f: impl FnOnce(&WinitWindow) -> R) -> Option<R> {
    use slint::winit_030::WinitWindowAccessor;
    app.window().with_winit_window(f)
}

/// Прозоре вікно незмінного розміру: біля трею (або на збереженому місці, якщо закріплене).
fn place(st: &Rc<RefCell<State>>, app: &Popup, w: &WinitWindow) {
    let s = st.borrow();
    let k = app.window().scale_factor();
    let m = app.get_margin();
    let width = ((360.0 + 2.0 * m) * k).round() as i32;
    let height = ((app.get_max_card() + 2.0 * m) * k).round() as i32;
    let wa = plat::work_area(w);
    let (mut x, mut y, anchor_top) = plat::popup_origin(w, width, height);
    if let (true, Some(l), Some(t)) = (s.settings.pinned, s.settings.left, s.settings.top) {
        (x, y) = (l, t);
    }
    app.set_anchor_top(anchor_top);
    x = x.clamp(wa.left, (wa.right - width).max(wa.left));
    y = y.clamp(wa.top, (wa.bottom - height).max(wa.top));
    plat::set_bounds(w, plat::Rect { left: x, top: y, right: x + width, bottom: y + height });
}

/// Верх картки висотою `card` (лог.) у клієнтських координатах вікна, разом із тінню.
fn card_top(app: &Popup, w: &WinitWindow, card: f32) -> i32 {
    let k = app.window().scale_factor();
    let r = plat::window_rect(w);
    (r.bottom - r.top) - ((card + 2.0 * app.get_margin()) * k).ceil() as i32
}

/// Мишу ловить лише картка (Windows); поки висота змінюється — більша з двох, потім нова.
fn update_region(st: &Rc<RefCell<State>>, app: &Popup) {
    let new = app.get_natural_height();
    let (old, generation) = {
        let mut s = st.borrow_mut();
        s.region_gen += 1;
        (std::mem::replace(&mut s.card_h, new), s.region_gen)
    };
    with_win(app, |w| plat::set_hit_region(w, card_top(app, w, old.max(new))));
    let (st2, weak) = (st.clone(), app.as_weak());
    slint::Timer::single_shot(Duration::from_millis(280), move || {
        if st2.borrow().region_gen != generation {
            return;
        }
        if let Some(app) = weak.upgrade() {
            with_win(&app, |w| plat::set_hit_region(w, card_top(&app, w, new)));
        }
    });
}

/// `activate` — забрати фокус (клік); при наведенні панель просто випливає.
fn show_popup(st: &Rc<RefCell<State>>, app: &Popup, activate: bool) {
    {
        let mut s = st.borrow_mut();
        s.show_tomorrow = false;
        s.hover_mode = !activate;
        s.hide_timer.stop();
    }
    app.set_hover_label("".into());
    if !app.window().is_visible() {
        // стартуємо зі згорнутої картки
        app.set_anim_time(0);
        app.set_shown(false);
        app.set_page(0);
    }
    render(st, app);
    let _ = app.show();
    let (st2, weak) = (st.clone(), app.as_weak());
    let finish = move |tries: u32| -> bool {
        let Some(app) = weak.upgrade() else { return true };
        let placed = with_win(&app, |w| {
            plat::prepare(w);
            place(&st2, &app, w);
        });
        if placed.is_none() {
            return tries > 20;
        }
        st2.borrow_mut().card_h = 0.0;
        update_region(&st2, &app);
        // наведення — повільніше, клік — швидше
        app.set_anim_time(if activate { 220 } else { 380 });
        app.set_shown(true);
        if activate {
            with_win(&app, plat::focus);
        }
        true
    };
    // кадр зі згорнутою карткою має намалюватися, щоб анімація стартувала з нього
    fn retry(f: Rc<dyn Fn(u32) -> bool>, tries: u32) {
        slint::Timer::single_shot(Duration::from_millis(16), move || {
            if !f(tries) {
                retry(f.clone(), tries + 1);
            }
        });
    }
    retry(Rc::new(finish), 0);
}

/// Картка швидко опускається й гасне, потім вікно ховається.
fn hide_popup(st: &Rc<RefCell<State>>, app: &Popup) {
    {
        let mut s = st.borrow_mut();
        s.hover_mode = false;
        s.last_hidden = Instant::now();
    }
    if !app.window().is_visible() {
        return;
    }
    app.set_anim_time(150);
    app.set_shown(false);
    let weak = app.as_weak();
    st.borrow().hide_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(160), move || {
        if let Some(app) = weak.upgrade() {
            let _ = app.hide();
            app.set_page(0);
        }
    });
}

fn toggle_popup(st: &Rc<RefCell<State>>, app: &Popup) {
    if app.window().is_visible() && app.get_shown() {
        if st.borrow().hover_mode {
            // відкрите наведенням — клік його «закріплює» до кліку поза вікном
            st.borrow_mut().hover_mode = false;
            with_win(app, plat::focus);
            return;
        }
        hide_popup(st, app);
        return;
    }
    // клік по іконці спершу забирає фокус у вікна (воно ховається) — не відкриваємо його знову
    if st.borrow().last_hidden.elapsed() < Duration::from_millis(400) {
        return;
    }
    show_popup(st, app, true);
}

/// Через мить після того, як курсор пішов з іконки чи вікна: якщо його немає ніде — ховаємо.
fn hover_check(st: &Rc<RefCell<State>>, app: &Popup) {
    let (st2, weak) = (st.clone(), app.as_weak());
    slint::Timer::single_shot(Duration::from_millis(350), move || {
        let Some(app) = weak.upgrade() else { return };
        let s = st2.borrow();
        if !s.hover_mode || s.settings.pinned || s.over_icon || s.over_popup || !app.window().is_visible() {
            return;
        }
        let over = with_win(&app, |w| {
            let k = app.window().scale_factor();
            let m = (app.get_margin() * k) as i32;
            let mut r = plat::window_rect(w);
            r.top += card_top(&app, w, s.card_h) + m;
            r.left += m;
            r.right -= m;
            r.bottom -= m;
            plat::cursor_in(&r)
        })
        .flatten();
        if over == Some(true) {
            return;
        }
        drop(s);
        hide_popup(&st2, &app);
    });
}

fn quit(st: &Rc<RefCell<State>>) {
    st.borrow().settings.save();
    plat::remove_tray();
    let _ = slint::quit_event_loop();
}

/// ОС забирає вказівник під час перетягування вікна й «ковтає» відпускання кнопки.
fn release_pointer(app: &Popup) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let weak = app.as_weak();
    slint::Timer::single_shot(Duration::from_millis(30), move || {
        if let Some(app) = weak.upgrade() {
            let w = app.window();
            w.dispatch_event(WindowEvent::PointerReleased {
                position: slint::LogicalPosition::new(1.0, 1.0),
                button: PointerEventButton::Left,
            });
            w.dispatch_event(WindowEvent::PointerExited);
        }
    });
}

// ---------- main ----------

/// Вікно-панель не має з'являтися на панелі завдань.
fn window_attributes(
    a: slint::winit_030::winit::window::WindowAttributes,
) -> slint::winit_030::winit::window::WindowAttributes {
    #[cfg(windows)]
    {
        use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
        a.with_skip_taskbar(true).with_resizable(false)
    }
    #[cfg(target_os = "linux")]
    {
        // X11: «утилітне» вікно без кнопки на панелі; Wayland це ігнорує
        use slint::winit_030::winit::platform::x11::{WindowAttributesExtX11, WindowType};
        a.with_x11_window_type(vec![WindowType::Utility]).with_resizable(false)
    }
}

/// Друга копія програми попросила показати панель (Linux).
fn on_second_launch() {
    let _ = slint::invoke_from_event_loop(|| {
        with_ctx(|st, app| {
            let (st, app) = (st.clone(), app.clone_strong());
            show_popup(&st, &app, true);
        })
    });
}

fn main() -> Result<(), slint::PlatformError> {
    if !plat::single_instance(on_second_launch) {
        return Ok(());
    }

    // Skia без відеокарти: текст із хінтингом (чіткий дрібний шрифт), пам'яті трохи більше.
    // Запасний варіант — простий програмний рендер Slint. SVITLO_RENDERER=software — примусово.
    let preferred = std::env::var("SVITLO_RENDERER").unwrap_or_else(|_| "skia-software".into());
    let mut renderers = vec![preferred];
    if renderers[0] != "software" {
        renderers.push("software".into());
    }
    let mut selected = Err(slint::PlatformError::NoPlatform);
    for r in renderers {
        selected = slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name(r)
            .with_winit_window_attributes_hook(window_attributes)
            .select();
        if selected.is_ok() {
            break;
        }
    }
    selected?;

    let settings = Settings::load();
    let mut state = State {
        settings,
        data: HashMap::new(),
        fetched_at: HashMap::new(),
        last_error: None,
        fetching: false,
        last_fetch: None,
        last_agg_fetch: None,
        show_tomorrow: false,
        last_slot: None,
        notified_pre: None,
        last_hidden: Instant::now() - Duration::from_secs(10),
        started: Instant::now(),
        promoted: false,
        tray_key: String::new(),
        settings_dirty: false,
        hover_mode: false,
        over_icon: false,
        over_popup: false,
        hide_timer: slint::Timer::default(),
        card_h: 0.0,
        region_gen: 0,
    };
    // кеш: щоб без інтернету (а при відключенні його часто немає) графік усе одно був
    if let Some(html) = settings::read_cache("chernivtsi.html") {
        if let Ok(r) = data::parse_chernivtsi(&html) {
            state.data.insert(r.id.clone(), r);
        }
    }
    if let Some(json) = settings::read_cache("aggregator.json") {
        for r in data::parse_aggregator(&json).unwrap_or_default() {
            state.data.insert(r.id.clone(), r);
        }
    }
    let st = Rc::new(RefCell::new(state));

    let app = Popup::new()?;
    CTX.with(|c| *c.borrow_mut() = Some((st.clone(), app.as_weak())));

    // --- колбеки інтерфейсу ---
    {
        let st = st.clone();
        let weak = app.as_weak();
        app.on_page_changed(move || {
            let Some(app) = weak.upgrade() else { return };
            match app.get_page() {
                1 => fill_regions(&st, &app, &app.get_region_filter()),
                2 => fill_groups(&st, &app),
                3 => load_settings_ui(&st, &app),
                _ => render(&st, &app),
            }
            // висоту картки анімує Slint; тут лише область, що ловить мишу
            update_region(&st, &app);
        });
    }
    {
        let st = st.clone();
        let weak = app.as_weak();
        app.on_filter_changed(move |f| {
            if let Some(app) = weak.upgrade() {
                fill_regions(&st, &app, &f);
            }
        });
    }
    {
        let st = st.clone();
        let weak = app.as_weak();
        app.on_pick_region(move |id| {
            let Some(app) = weak.upgrade() else { return };
            {
                let mut s = st.borrow_mut();
                if s.settings.region != id.as_str() {
                    s.settings.region = id.to_string();
                    s.settings.group_id = None;
                    s.last_slot = None;
                    s.notified_pre = None;
                    s.last_error = None;
                    s.settings.save();
                }
            }
            update_tray(&st);
            render(&st, &app);
            refresh(true);
        });
    }
    {
        let st = st.clone();
        let weak = app.as_weak();
        app.on_pick_group(move |g| {
            let Some(app) = weak.upgrade() else { return };
            {
                let mut s = st.borrow_mut();
                s.settings.group_id = Some(g.to_string());
                s.last_slot = None;
                s.notified_pre = None;
                s.settings.save();
            }
            update_tray(&st);
            render(&st, &app);
        });
    }
    {
        let st = st.clone();
        let weak = app.as_weak();
        app.on_toggle_pin(move || {
            let Some(app) = weak.upgrade() else { return };
            use slint::winit_030::WinitWindowAccessor;
            let pos = app.window().with_winit_window(|w| w.outer_position().ok()).flatten();
            {
                let mut s = st.borrow_mut();
                s.settings.pinned = !s.settings.pinned;
                if let Some(p) = pos {
                    s.settings.left = Some(p.x);
                    s.settings.top = Some(p.y);
                }
                s.settings.save();
            }
            render(&st, &app);
        });
    }
    app.on_refresh(|| refresh(true));
    app.set_is_windows(cfg!(windows));
    {
        let st = st.clone();
        let weak = app.as_weak();
        app.on_outside_click(move || {
            if let Some(app) = weak.upgrade() {
                if !st.borrow().settings.pinned {
                    hide_popup(&st, &app);
                }
            }
        });
    }
    {
        let st = st.clone();
        let weak = app.as_weak();
        app.on_toggle_day(move || {
            let Some(app) = weak.upgrade() else { return };
            let v = !st.borrow().show_tomorrow;
            st.borrow_mut().show_tomorrow = v;
            render(&st, &app);
        });
    }
    {
        let weak = app.as_weak();
        app.on_drag(move || {
            let Some(app) = weak.upgrade() else { return };
            use slint::winit_030::WinitWindowAccessor;
            app.window().with_winit_window(|w| {
                let _ = w.drag_window();
            });
            release_pointer(&app);
        });
    }
    {
        let st = st.clone();
        let weak = app.as_weak();
        app.on_settings_changed(move || {
            let Some(app) = weak.upgrade() else { return };
            let autostart = app.get_autostart();
            let on_taskbar = app.get_on_taskbar();
            {
                let mut s = st.borrow_mut();
                let minutes = app.get_notify_minutes().clamp(1, 180) as u32;
                if minutes != s.settings.notify_minutes {
                    s.notified_pre = None;
                }
                s.settings.notify = app.get_notify();
                s.settings.notify_minutes = minutes;
                s.settings.notify_at_start = app.get_notify_at_start();
                s.settings.notify_power_back = app.get_notify_power_back();
                if s.settings.hover_open != app.get_hover_open() {
                    s.settings.hover_open = app.get_hover_open();
                    plat::set_show_tip(!s.settings.hover_open);
                }
                if s.settings.show_on_taskbar != on_taskbar {
                    s.settings.show_on_taskbar = on_taskbar;
                    s.promoted = plat::set_taskbar_promoted(on_taskbar);
                }
                s.settings.save();
            }
            if autostart != plat::autostart() {
                plat::set_autostart(autostart);
            }
            update_tray(&st);
        });
    }
    {
        let st = st.clone();
        app.on_test_notify(move || {
            let s = st.borrow();
            let m = s.settings.notify_minutes;
            plat::notify(
                &format!("Відключення через {m} хв"),
                &format!("Так виглядатиме попередження · група {}", s.group().unwrap_or_default()),
            );
        });
    }
    {
        let st = st.clone();
        app.on_open_source(move || {
            let cv = st.borrow().settings.region == data::CHERNIVTSI_ID;
            plat::open_url(if cv { data::CHERNIVTSI_URL } else { data::AGGREGATOR_SITE });
        });
    }
    {
        let st = st.clone();
        app.on_quit(move || quit(&st));
    }

    // --- події вікна: втрата фокусу ховає вікно, переміщення запам'ятовуємо ---
    {
        use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
        let st = st.clone();
        let weak = app.as_weak();
        app.window().on_winit_window_event(move |_, ev| {
            match ev {
                WindowEvent::Focused(false) => {
                    if !st.borrow().settings.pinned {
                        if let Some(app) = weak.upgrade() {
                            let (st, app2) = (st.clone(), app.as_weak());
                            // не всередині обробника подій winit
                            slint::Timer::single_shot(Duration::from_millis(1), move || {
                                if let Some(app) = app2.upgrade() {
                                    hide_popup(&st, &app);
                                }
                            });
                        }
                    }
                }
                WindowEvent::CursorEntered { .. } => {
                    st.borrow_mut().over_popup = true;
                }
                WindowEvent::CursorLeft { .. } => {
                    st.borrow_mut().over_popup = false;
                    if let Some(app) = weak.upgrade() {
                        hover_check(&st, &app);
                    }
                }
                WindowEvent::MouseInput { state, .. } if state.is_pressed() => {
                    // клік усередині — вікно більше не ховається саме, коли курсор іде
                    st.borrow_mut().hover_mode = false;
                }
                WindowEvent::Moved(p) => {
                    let mut s = st.borrow_mut();
                    if s.settings.pinned {
                        s.settings.left = Some(p.x);
                        s.settings.top = Some(p.y);
                        s.settings_dirty = true;
                    }
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    use slint::winit_030::winit::keyboard::{Key, NamedKey};
                    if event.logical_key == Key::Named(NamedKey::Escape) && event.state.is_pressed() {
                        if let Some(app) = weak.upgrade() {
                            if app.get_page() != 0 {
                                app.set_page(0);
                                app.invoke_page_changed();
                            } else {
                                let (st, app2) = (st.clone(), app.as_weak());
                                slint::Timer::single_shot(Duration::from_millis(1), move || {
                                    if let Some(app) = app2.upgrade() {
                                        hide_popup(&st, &app);
                                    }
                                });
                            }
                        }
                        return EventResult::PreventDefault;
                    }
                }
                _ => {}
            }
            EventResult::Propagate
        });
    }

    // --- трей ---
    {
        plat::create_tray(move |ev| {
            // відкладаємо: ми зараз усередині віконної процедури трею
            let _ = slint::invoke_from_event_loop(move || with_ctx(|st, app| {
                let (st, app) = (st.clone(), app.clone_strong());
                match ev {
                    plat::TrayEvent::LeftClick => toggle_popup(&st, &app),
                    plat::TrayEvent::HoverStart => {
                        st.borrow_mut().over_icon = true;
                        let enabled = st.borrow().settings.hover_open;
                        if enabled && !(app.window().is_visible() && app.get_shown()) {
                            show_popup(&st, &app, false);
                        }
                    }
                    plat::TrayEvent::HoverEnd => {
                        st.borrow_mut().over_icon = false;
                        hover_check(&st, &app);
                    }
                    plat::TrayEvent::BalloonClick => show_popup(&st, &app, true),
                    plat::TrayEvent::Menu(plat::MENU_OPEN) => show_popup(&st, &app, true),
                    plat::TrayEvent::Menu(plat::MENU_REFRESH) => refresh(true),
                    plat::TrayEvent::Menu(plat::MENU_SETTINGS) => {
                        show_popup(&st, &app, true);
                        app.set_anim_time(240);
                        app.set_page(3);
                        app.invoke_page_changed();
                    }
                    plat::TrayEvent::Menu(plat::MENU_QUIT) => quit(&st),
                    plat::TrayEvent::Menu(_) => {}
                }
            }));
        });
    }

    // --- таймер: статус кожні 20 с, графік кожні 10 хв (при помилці — щохвилини) ---
    let timer = slint::Timer::default();
    {
        let st = st.clone();
        let weak = app.as_weak();
        timer.start(slint::TimerMode::Repeated, Duration::from_secs(20), move || {
            try_promote(&st);
            let (due, dirty) = {
                let s = st.borrow();
                let every = if s.last_error.is_some() { 60 } else { 600 };
                (s.last_fetch.is_none_or(|t| t.elapsed() > Duration::from_secs(every)), s.settings_dirty)
            };
            if dirty {
                let mut s = st.borrow_mut();
                s.settings_dirty = false;
                s.settings.save();
            }
            if due {
                refresh(false);
            }
            update_tray(&st);
            if let Some(app) = weak.upgrade() {
                if app.window().is_visible() && app.get_page() == 0 {
                    render(&st, &app);
                }
            }
        });
    }

    plat::set_show_tip(!st.borrow().settings.hover_open);
    update_tray(&st);
    try_promote(&st);
    refresh(true);
    if std::env::args().any(|a| a == "--show") {
        show_popup(&st, &app, true);
    }
    // для перевірки анімацій без миші: сам перемикає сторінки
    let demo = slint::Timer::default();
    if std::env::args().any(|a| a == "--demo-pages") {
        show_popup(&st, &app, true);
        let weak = app.as_weak();
        let step = std::cell::Cell::new(0usize);
        demo.start(slint::TimerMode::Repeated, Duration::from_millis(1200), move || {
            let Some(app) = weak.upgrade() else { return };
            let pages = [3, 0, 1, 0];
            app.invoke_go(pages[step.get() % pages.len()]);
            step.set(step.get() + 1);
        });
    }

    slint::run_event_loop_until_quit()
}
