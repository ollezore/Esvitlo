//! Рендер сторінок у PNG без вікон ОС: cargo run --release --example preview -- <out_dir>
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, ModelRc, VecModel};

slint::include_modules!();

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

fn seg(start: i32, end: i32, kind: i32) -> Seg {
    Seg { start, end, kind, label: format!("{start}-{end}").into() }
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let app = Popup::new().unwrap();
    app.set_region_name("Дніпропетровська обл.".into());
    app.set_group_name("3.1".into());
    app.set_badge("Відключення".into());
    app.set_badge_kind(1);
    app.set_caption("триває".into());
    app.set_headline("20:30 – 22:30".into());
    app.set_sub("Потім 22:30 – 23:00 · можливе заживлення".into());
    app.set_now_text("Зараз 21:02".into());
    app.set_foot_text("Київський час · оновлено 21:00".into());
    app.set_day_label("Сьогодні · завтра ›".into());
    app.set_has_tomorrow(true);
    app.set_show_now(true);
    app.set_now_frac(0.876);
    app.set_segments(ModelRc::new(VecModel::from(vec![
        seg(0, 12, 0), seg(12, 16, 1), seg(16, 17, 2), seg(17, 30, 0), seg(30, 36, 1), seg(36, 37, 2),
        seg(37, 41, 0), seg(41, 45, 1), seg(45, 46, 2), seg(46, 48, 0),
    ])));
    let r = |id: &str, name: &str, source: &str, kind: i32, sel: bool| RegionItem {
        id: id.into(), name: name.into(), source: source.into(), kind, selected: sel, header: false,
    };
    let h = |t: &str| RegionItem { name: t.into(), header: true, ..Default::default() };
    app.set_regions(ModelRc::new(VecModel::from(vec![
        h("МІСТА"),
        r("kyiv", "Київ", "YASNO", 2, false),
        r("d", "м. Дніпро (ДнЕМ)", "YASNO", 2, false),
        h("ОБЛАСТІ"),
        r("a", "Вінницька область", "Обленерго", 0, false),
        r("b", "Дніпропетровська область", "ДТЕК", 1, true),
        r("c", "Житомирська область", "Обленерго", 0, false),
        r("e", "Київська область", "ДТЕК", 1, false),
        r("f", "Львівська область", "Обленерго", 0, false),
    ])));
    let groups: Vec<GroupItem> = (1..=18).map(|i| GroupItem { id: format!("{i}.1").into(), selected: i == 3 }).collect();
    app.set_groups(ModelRc::new(VecModel::from(groups)));
    app.set_source_name("агрегатор ДТЕК / YASNO / обленерго".into());
    app.set_autostart(true);
    app.show().unwrap();

    for (page, name) in [(0, "main"), (1, "regions"), (2, "groups"), (3, "settings")] {
        app.set_page(page);
        for _ in 0..3 {
            slint::platform::update_timers_and_animations();
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        let (w, hgt) = ((360.0 + 2.0 * app.get_margin()) as u32, (app.get_max_card() + 2.0 * app.get_margin()) as u32);
        window.set_size(slint::PhysicalSize::new(w, hgt));
        for _ in 0..2 {
            slint::platform::update_timers_and_animations();
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        window.request_redraw();
        let mut buf = vec![Rgb565Pixel::default(); (w * hgt) as usize];
        window.draw_if_needed(|r| {
            r.render(&mut buf, w as usize);
        });
        let mut img = image::RgbImage::new(w, hgt);
        for (i, p) in buf.iter().enumerate() {
            img.put_pixel(i as u32 % w, i as u32 / w, image::Rgb([p.red(), p.green(), p.blue()]));
        }
        img.save(format!("{out}/{name}.png")).unwrap();
        println!("{name}: {w}x{hgt}");
    }
}
