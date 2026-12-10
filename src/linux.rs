//! Linux: іконка в треї (StatusNotifierItem через D-Bus — KDE, XFCE, Cinnamon, GNOME з AppIndicator),
//! сповіщення (org.freedesktop.Notifications), автозапуск (~/.config/autostart), завантаження через curl.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Mutex;

use ksni::blocking::{Handle, TrayMethods};
use slint::winit_030::winit::window::Window as WinitWindow;

pub use crate::common::*;

// ---------- один екземпляр ----------

const INSTANCE_PORT: u16 = 47_862;

/// false — програма вже запущена (їй надіслано прохання показати панель).
pub fn single_instance(on_second_launch: fn()) -> bool {
    match TcpListener::bind(("127.0.0.1", INSTANCE_PORT)) {
        Ok(listener) => {
            std::thread::spawn(move || {
                for mut conn in listener.incoming().flatten() {
                    let mut buf = [0u8; 4];
                    if conn.read_exact(&mut buf).is_ok() && &buf == b"SHOW" {
                        on_second_launch();
                    }
                }
            });
            true
        }
        Err(_) => match TcpStream::connect(("127.0.0.1", INSTANCE_PORT)) {
            Ok(mut s) => {
                let _ = s.write_all(b"SHOW");
                false
            }
            Err(_) => true, // порт зайнятий кимось іншим — не заважаємо запуску
        },
    }
}

// ---------- трей ----------

/// Де клікнули по іконці (якщо оточення це повідомляє) — біля цієї точки ставимо панель.
static LAST_CLICK: Mutex<Option<(i32, i32)>> = Mutex::new(None);

struct SvitloTray {
    handler: Box<dyn Fn(TrayEvent) + Send>,
    icon: ksni::Icon,
    tooltip: String,
}

fn ksni_icon(rgb: [u8; 3]) -> ksni::Icon {
    let size = 48u32;
    // StatusNotifierItem хоче ARGB32 у мережевому порядку байтів
    let rgba = bolt_rgba(rgb, size);
    let mut data = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        data.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
    }
    ksni::Icon { width: size as i32, height: size as i32, data }
}

impl ksni::Tray for SvitloTray {
    fn id(&self) -> String {
        "svitlo".into()
    }
    fn title(&self) -> String {
        "Світло".into()
    }
    fn icon_name(&self) -> String {
        String::new()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: "Світло".into(), description: self.tooltip.clone(), ..Default::default() }
    }
    fn activate(&mut self, x: i32, y: i32) {
        *LAST_CLICK.lock().unwrap() = (x != 0 || y != 0).then_some((x, y));
        (self.handler)(TrayEvent::LeftClick);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let item = |label: &str, id: u32| -> ksni::MenuItem<Self> {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |t: &mut Self| (t.handler)(TrayEvent::Menu(id))),
                ..Default::default()
            }
            .into()
        };
        vec![
            item("Відкрити", MENU_OPEN),
            item("Оновити графік", MENU_REFRESH),
            item("Налаштування…", MENU_SETTINGS),
            ksni::MenuItem::Separator,
            item("Вийти", MENU_QUIT),
        ]
    }
}

static TRAY: Mutex<Option<Handle<SvitloTray>>> = Mutex::new(None);

/// false — в оточенні немає трею (наприклад, GNOME без розширення AppIndicator).
pub fn create_tray(handler: impl Fn(TrayEvent) + Send + 'static) -> bool {
    let tray = SvitloTray { handler: Box::new(handler), icon: ksni_icon(GRAY), tooltip: "Світло".into() };
    match tray.spawn() {
        Ok(h) => {
            *TRAY.lock().unwrap() = Some(h);
            true
        }
        Err(_) => false,
    }
}

pub fn set_tray(color: [u8; 3], tip: &str) {
    if let Some(h) = TRAY.lock().unwrap().as_ref() {
        let icon = ksni_icon(color);
        let tip = tip.to_string();
        let _ = h.update(move |t| {
            t.icon = icon;
            t.tooltip = tip;
        });
    }
}

/// Сповіщення робочого столу. Окремий потік — виклик D-Bus не гальмує інтерфейс.
pub fn notify(title: &str, text: &str) {
    let (title, text) = (title.to_string(), text.to_string());
    std::thread::spawn(move || {
        let _ = notify_rust::Notification::new()
            .appname("Світло")
            .summary(&title)
            .body(&text)
            .icon("dialog-warning")
            .show();
    });
}

/// На Linux підказку показує сама панель задач — налаштування не потрібне.
pub fn set_show_tip(_on: bool) {}

pub fn remove_tray() {
    if let Some(h) = TRAY.lock().unwrap().take() {
        h.shutdown();
    }
}

// ---------- вікно ----------

pub fn prepare(_w: &WinitWindow) {}

/// Монітор, де клікнули (або основний), фізичні пікселі.
pub fn work_area(w: &WinitWindow) -> Rect {
    let click = *LAST_CLICK.lock().unwrap();
    let monitors: Vec<_> = w.available_monitors().collect();
    let pick = click
        .and_then(|(x, y)| {
            monitors.iter().find(|m| {
                let (p, s) = (m.position(), m.size());
                x >= p.x && x < p.x + s.width as i32 && y >= p.y && y < p.y + s.height as i32
            })
        })
        .cloned()
        .or_else(|| w.primary_monitor())
        .or_else(|| w.current_monitor());
    match pick {
        Some(m) => {
            let (p, s) = (m.position(), m.size());
            Rect { left: p.x, top: p.y, right: p.x + s.width as i32, bottom: p.y + s.height as i32 }
        }
        None => Rect { left: 0, top: 0, right: 1920, bottom: 1080 },
    }
}

/// Де поставити вікно: біля місця кліку по іконці (панель зверху — під нею, знизу — над нею),
/// інакше правий нижній кут над типовою панеллю. Третє значення — картка притиснута до верху вікна.
pub fn popup_origin(w: &WinitWindow, width: i32, height: i32) -> (i32, i32, bool) {
    let m = work_area(w);
    let panel = (48.0 * w.scale_factor()) as i32;
    match *LAST_CLICK.lock().unwrap() {
        Some((x, y)) => {
            let top_half = y < (m.top + m.bottom) / 2;
            let x = (x - width / 2).clamp(m.left, m.right - width);
            if top_half { (x, (y + panel / 2).max(m.top), true) } else { (x, (y - panel / 2 - height).max(m.top), false) }
        }
        None => (m.right - width, m.bottom - panel - height, false),
    }
}

/// Прозоре вікно на Linux не має «дірок» для миші — клік поза карткою закриває панель (див. app.slint).
pub fn set_hit_region(_w: &WinitWindow, _top: i32) {}

pub fn set_bounds(w: &WinitWindow, r: Rect) {
    use slint::winit_030::winit::dpi::{PhysicalPosition, PhysicalSize};
    // на Wayland позицію задає композитор — тоді просто ігнорується
    w.set_outer_position(PhysicalPosition::new(r.left, r.top));
    let _ = w.request_inner_size(PhysicalSize::new((r.right - r.left) as u32, (r.bottom - r.top) as u32));
}

pub fn window_rect(w: &WinitWindow) -> Rect {
    let p = w.outer_position().unwrap_or_default();
    let s = w.outer_size();
    Rect { left: p.x, top: p.y, right: p.x + s.width as i32, bottom: p.y + s.height as i32 }
}

/// Глобальну позицію курсора на Linux (особливо Wayland) не дізнатися — покладаємось на події вікна.
pub fn cursor_in(_r: &Rect) -> Option<bool> {
    None
}

pub fn focus(w: &WinitWindow) {
    w.focus_window();
}

pub fn open_url(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

// ---------- мережа ----------

/// HTTPS через системний curl: без OpenSSL-залежностей у збірці.
pub fn http_get(url: &str) -> Result<String, String> {
    let out = std::process::Command::new("curl")
        .args(["-fsSL", "--compressed", "--max-time", "25", "-A", "Mozilla/5.0 (X11; Linux x86_64) Esvitlo/1.0", url])
        .output()
        .map_err(|_| "не знайдено curl (встановіть пакет curl)".to_string())?;
    if out.status.success() {
        String::from_utf8(out.stdout).map_err(|e| e.to_string())
    } else {
        // 6/7/28 — немає мережі / з'єднання / тайм-аут
        Err(match out.status.code() {
            Some(6 | 7 | 28) => "немає з'єднання з інтернетом".into(),
            Some(22) => "сервер відповів помилкою".into(),
            _ => String::from_utf8_lossy(&out.stderr).trim().to_string(),
        })
    }
}

// ---------- автозапуск ----------

fn desktop_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("autostart").join("svitlo.desktop"))
}

/// Усередині AppImage current_exe вказує на тимчасове монтування — беремо сам файл AppImage.
fn exec_path() -> String {
    std::env::var("APPIMAGE")
        .ok()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default())
}

pub fn autostart() -> bool {
    desktop_file().is_some_and(|p| p.exists())
}

pub fn set_autostart(on: bool) {
    let Some(path) = desktop_file() else { return };
    if on {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let exec = exec_path().replace('\\', "\\\\").replace('"', "\\\"");
        let _ = std::fs::write(
            path,
            format!(
                "[Desktop Entry]\nType=Application\nName=Світло\nComment=Графік відключень світла\nExec=\"{exec}\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
            ),
        );
    } else {
        let _ = std::fs::remove_file(path);
    }
}

/// «Завжди на панелі завдань» — лише Windows.
pub fn set_taskbar_promoted(_on: bool) -> bool {
    true
}
