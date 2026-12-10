//! Спільне для Windows і Linux: кольори, іконка-блискавка, події трею.

pub const GREEN: [u8; 3] = [0x3D, 0xDC, 0x97];
pub const RED: [u8; 3] = [0xF2, 0x66, 0x7A];
pub const AMBER: [u8; 3] = [0xF5, 0xC4, 0x51];
pub const GRAY: [u8; 3] = [0x9A, 0xA4, 0xB2];

#[cfg_attr(not(windows), allow(dead_code))]
pub enum TrayEvent {
    LeftClick,
    /// курсор навели на іконку (лише Windows)
    HoverStart,
    /// курсор пішов з іконки (лише Windows)
    HoverEnd,
    BalloonClick,
    Menu(u32),
}

pub const MENU_OPEN: u32 = 1;
pub const MENU_REFRESH: u32 = 2;
pub const MENU_SETTINGS: u32 = 3;
pub const MENU_QUIT: u32 = 9;

/// Прямокутник у фізичних пікселях екрана.
#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// Блискавка в координатах 32×32.
const BOLT: [(f32, f32); 7] = [(19., 1.), (5., 18.), (14., 18.), (11., 31.), (27., 12.), (18., 12.), (22., 1.)];

fn inside(px: f32, py: f32) -> bool {
    let mut c = false;
    let mut j = BOLT.len() - 1;
    for i in 0..BOLT.len() {
        let (xi, yi) = BOLT[i];
        let (xj, yj) = BOLT[j];
        if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
            c = !c;
        }
        j = i;
    }
    c
}

/// Блискавка потрібного кольору, RGBA (пряма альфа), згладжування 4×4.
pub fn bolt_rgba(rgb: [u8; 3], size: u32) -> Vec<u8> {
    let n = size as usize;
    let mut out = vec![0u8; n * n * 4];
    let k = 32.0 / size as f32;
    for y in 0..n {
        for x in 0..n {
            let mut hits = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    if inside((x as f32 + (sx as f32 + 0.5) / 4.0) * k, (y as f32 + (sy as f32 + 0.5) / 4.0) * k) {
                        hits += 1;
                    }
                }
            }
            let i = (y * n + x) * 4;
            out[i..i + 3].copy_from_slice(&rgb);
            out[i + 3] = (hits * 255 / 16) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn bolt_has_pixels() {
        let px = super::bolt_rgba(super::GREEN, 32);
        let solid = px.chunks_exact(4).filter(|p| p[3] == 255).count();
        assert!(solid > 150 && solid < 600, "solid={solid}");
    }
}
