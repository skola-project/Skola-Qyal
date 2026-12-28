//! Kimih, il gatto animato di Skola. Pensierino pixel-art disegnato con mezzi blocchi
//! (▀) e colori 24-bit: pensa quando Jyaq pensa, scrive quando Jyaq scrive.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Style};

pub const GRID_W: u16 = 36;
pub const PIXEL_H: usize = 20;
pub const CELL_H: u16 = 10; // PIXEL_H / 2

type Rgb = (u8, u8, u8);

const CARD: Rgb = (246, 240, 250);
const CARD_EDGE: Rgb = (228, 217, 236);
const SHADOW: Rgb = (232, 223, 239);
const DARK: Rgb = (58, 51, 64);
const DARK_HI: Rgb = (78, 69, 88);
const PINK: Rgb = (255, 143, 163);
const PINK_HI: Rgb = (255, 190, 203);
const PINK_SOFT: Rgb = (255, 176, 190);
const PURPLE: Rgb = (164, 140, 214);
const PURPLE_HI: Rgb = (211, 182, 255);
const PURPLE_SOFT: Rgb = (206, 190, 236);
const SCREEN: Rgb = (36, 30, 40);
const MIDNIGHT: Rgb = (45, 38, 56);
const LAPTOP: Rgb = (124, 107, 176);
const LAPTOP_HI: Rgb = (160, 145, 208);
const LAPTOP_LO: Rgb = (96, 83, 146);
const MINT: Rgb = (126, 224, 163);
const GOLD: Rgb = (255, 211, 110);
const WHITE: Rgb = (255, 255, 255);
const TEAR: Rgb = (143, 211, 255);
const SPIN_IDLE: Rgb = (221, 211, 230);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MascotState {
    Idle,
    Thinking,
    Writing,
    Working,
    Happy,
    Error,
}

impl MascotState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Thinking => "Thinking",
            Self::Writing => "Writing",
            Self::Working => "Working",
            Self::Happy => "Happy",
            Self::Error => "Error",
        }
    }
}

pub struct Kimih {
    pub state: MascotState,
    pub frame: usize,
}

impl Default for Kimih {
    fn default() -> Self {
        Self::new()
    }
}

impl Kimih {
    pub fn new() -> Self {
        Self {
            state: MascotState::Idle,
            frame: 0,
        }
    }

    pub fn set_state(&mut self, state: MascotState) {
        if self.state != state {
            self.state = state;
            self.frame = 0;
        }
    }

    pub fn tick(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    /// Titolo mostrato nel fumetto accanto a Kimih.
    pub fn title(&self) -> &'static str {
        match self.state {
            MascotState::Idle => "Kimih è pronto",
            MascotState::Thinking => "Kimih sta pensando…",
            MascotState::Writing => "Kimih scrive…",
            MascotState::Working => "Kimih lavora…",
            MascotState::Happy => "Kimih è felice!",
            MascotState::Error => "Kimih è triste…",
        }
    }

    /// Versione compatta (terminali piccoli o fallback senza pixel art).
    pub fn mini_face(&self) -> String {
        match self.state {
            MascotState::Idle => "(=^.^=)".into(),
            MascotState::Thinking => {
                let dots = match (self.frame / 2) % 3 {
                    0 => ".",
                    1 => "..",
                    _ => "...",
                };
                format!("(=o.o=){dots}")
            }
            MascotState::Writing => "(=^.^=)✎".into(),
            MascotState::Working => "(=•ᴗ•=)⚙".into(),
            MascotState::Happy => "(^◕ᴗ◕^)✧".into(),
            MascotState::Error => "(=T.T=)".into(),
        }
    }

    pub fn mini_color(&self) -> Color {
        match self.state {
            MascotState::Error => Color::Rgb(143, 211, 255),
            MascotState::Working => Color::Rgb(255, 211, 110),
            MascotState::Happy => Color::Rgb(255, 143, 163),
            MascotState::Thinking => Color::Rgb(211, 182, 255),
            _ => Color::Rgb(255, 176, 190),
        }
    }

    /// Disegna la griglia pixel-art come celle `▀` (36 colonne × 10 righe).
    pub fn render_grid(&self, buf: &mut Buffer, x: u16, y: u16, panel_bg: Color) {
        let canvas = self.build_canvas();
        let bg_rgb = match panel_bg {
            Color::Rgb(r, g, b) => (r, g, b),
            _ => (27, 21, 31),
        };
        let buf_area = buf.area;
        for cy in 0..CELL_H {
            for cx in 0..GRID_W {
                let px = x + cx;
                let py = y + cy;
                if px >= buf_area.right()
                    || py >= buf_area.bottom()
                    || px < buf_area.left()
                    || py < buf_area.top()
                {
                    continue;
                }
                let top = canvas.get(cx as i32, (cy * 2) as i32).unwrap_or(bg_rgb);
                let bottom = canvas.get(cx as i32, (cy * 2 + 1) as i32).unwrap_or(bg_rgb);
                let fg = Color::Rgb(top.0, top.1, top.2);
                let bg = Color::Rgb(bottom.0, bottom.1, bottom.2);
                let cell = &mut buf[(px, py)];
                cell.set_symbol("▀");
                cell.set_style(Style::default().fg(fg).bg(bg));
            }
        }
    }

    fn build_canvas(&self) -> Canvas {
        let mut c = Canvas::new();
        draw_card(&mut c);
        match self.state {
            MascotState::Idle => {
                let cyc = self.frame % 28;
                let tail = match cyc {
                    0..=6 => 0,
                    7..=13 => 1,
                    14..=20 => 2,
                    _ => 1,
                };
                draw_tail(&mut c, tail);
                draw_cat(&mut c);
                blush(&mut c);
                if cyc == 22 || cyc == 23 {
                    eyes_open_at(&mut c, 7);
                } else {
                    eyes_happy(&mut c);
                }
                mouth_w(&mut c);
            }
            MascotState::Thinking => {
                let cyc = self.frame % 12;
                let tail = match cyc {
                    0..=2 => 0,
                    3..=5 => 1,
                    6..=8 => 2,
                    _ => 1,
                };
                draw_tail(&mut c, tail);
                draw_cat(&mut c);
                blush(&mut c);
                eyes_open_at(&mut c, 6);
                mouth_o(&mut c);
                draw_thought_bubbles(&mut c, cyc);
            }
            MascotState::Writing => {
                let cyc = self.frame % 12;
                let typ = cyc % 4;
                let tap = (cyc / 2) % 2;
                draw_cat(&mut c);
                blush(&mut c);
                eyes_happy(&mut c);
                mouth_w(&mut c);
                // coda nascosta dietro il portatile: solo radice
                c.rect(21, 16, 2, 2, DARK);
                // zampina che digita
                c.rect(21, 17 - tap as i32, 3, 2, DARK);
                c.set(22, 17 - tap as i32, DARK_HI);
                draw_laptop(&mut c, typ);
            }
            MascotState::Working => {
                let cyc = self.frame % 16;
                let tail = match (cyc / 2) % 3 {
                    0 => 0,
                    1 => 1,
                    _ => 2,
                };
                draw_tail(&mut c, tail);
                draw_cat(&mut c);
                blush(&mut c);
                eyes_open_at(&mut c, 7);
                mouth_flat(&mut c);
                draw_spinner(&mut c, self.frame % 8);
                draw_terminal(&mut c, self.frame % 6);
            }
            MascotState::Happy => {
                let cyc = self.frame % 8;
                let tail = if cyc % 2 == 0 { 2 } else { 0 };
                draw_tail(&mut c, tail);
                draw_cat(&mut c);
                blush(&mut c);
                eyes_happy(&mut c);
                mouth_w(&mut c);
                draw_sparkles(&mut c, cyc);
            }
            MascotState::Error => {
                let cyc = self.frame % 12;
                draw_tail_droop(&mut c);
                draw_cat(&mut c);
                eyes_sad(&mut c);
                mouth_frown(&mut c);
                // lacrima che scende
                let ty = 11 + (cyc % 4) as i32;
                c.rect(6, ty, 1, 2, TEAR);
                c.set(6, ty + 2, (190, 230, 255));
            }
        }
        c
    }
}

struct Canvas {
    w: i32,
    h: i32,
    px: Vec<Option<Rgb>>,
}

impl Canvas {
    fn new() -> Self {
        Self {
            w: GRID_W as i32,
            h: PIXEL_H as i32,
            px: vec![None; GRID_W as usize * PIXEL_H],
        }
    }

    fn set(&mut self, x: i32, y: i32, color: Rgb) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.px[(y * self.w + x) as usize] = Some(color);
        }
    }

    fn clear(&mut self, x: i32, y: i32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.px[(y * self.w + x) as usize] = None;
        }
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Rgb) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.set(xx, yy, color);
            }
        }
    }

    fn get(&self, x: i32, y: i32) -> Option<Rgb> {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.px[(y * self.w + x) as usize]
        } else {
            None
        }
    }
}

fn draw_card(c: &mut Canvas) {
    c.rect(0, 0, GRID_W as i32, PIXEL_H as i32, CARD);
    // bordo interno morbido
    for x in 2..(GRID_W as i32 - 2) {
        c.set(x, 0, CARD_EDGE);
        c.set(x, PIXEL_H as i32 - 1, CARD_EDGE);
    }
    for y in 2..(PIXEL_H as i32 - 2) {
        c.set(0, y, CARD_EDGE);
        c.set(GRID_W as i32 - 1, y, CARD_EDGE);
    }
    // angoli arrotondati
    for (x, y) in [
        (0, 0),
        (1, 0),
        (0, 1),
        (35, 0),
        (34, 0),
        (35, 1),
        (0, 19),
        (1, 19),
        (0, 18),
        (35, 19),
        (34, 19),
        (35, 18),
    ] {
        c.clear(x, y);
    }
}

fn draw_cat(c: &mut Canvas) {
    // ombra a terra
    c.rect(3, 19, 22, 1, SHADOW);
    // orecchie
    c.rect(7, 0, 2, 1, DARK);
    c.rect(19, 0, 2, 1, DARK);
    c.rect(6, 1, 4, 1, DARK);
    c.rect(7, 1, 2, 1, PINK);
    c.rect(18, 1, 4, 1, DARK);
    c.rect(19, 1, 2, 1, PINK);
    c.rect(5, 2, 6, 1, DARK);
    c.rect(7, 2, 2, 1, PINK);
    c.rect(17, 2, 6, 1, DARK);
    c.rect(19, 2, 2, 1, PINK);
    // testa
    c.rect(5, 3, 18, 1, DARK);
    c.rect(4, 4, 20, 3, DARK);
    c.rect(3, 7, 22, 4, DARK);
    c.rect(4, 11, 20, 1, DARK);
    c.rect(5, 12, 18, 1, DARK);
    c.rect(6, 13, 16, 1, DARK);
    // corpo
    c.rect(8, 14, 12, 1, DARK);
    c.rect(7, 15, 14, 2, DARK);
    c.rect(6, 17, 16, 1, DARK);
    c.rect(6, 18, 6, 2, DARK);
    c.rect(16, 18, 6, 2, DARK);
    // riflessi
    c.rect(7, 4, 3, 1, DARK_HI);
    c.rect(5, 5, 2, 1, DARK_HI);
    c.rect(8, 15, 2, 1, DARK_HI);
    c.set(7, 16, DARK_HI);
}

fn draw_tail(c: &mut Canvas, phase: usize) {
    c.rect(21, 16, 2, 2, DARK);
    match phase {
        0 => {
            c.rect(23, 15, 2, 2, DARK);
            c.rect(24, 13, 2, 2, DARK);
            c.rect(25, 11, 2, 2, DARK);
            c.set(25, 11, DARK_HI);
        }
        1 => {
            c.rect(23, 16, 2, 2, DARK);
            c.rect(25, 15, 2, 2, DARK);
            c.rect(26, 13, 2, 2, DARK);
            c.rect(27, 11, 2, 2, DARK);
            c.set(27, 11, DARK_HI);
        }
        _ => {
            c.rect(23, 15, 2, 2, DARK);
            c.rect(25, 13, 2, 2, DARK);
            c.rect(27, 12, 2, 2, DARK);
            c.set(27, 12, DARK_HI);
        }
    }
}

fn draw_tail_droop(c: &mut Canvas) {
    c.rect(21, 16, 2, 2, DARK);
    c.rect(23, 17, 3, 2, DARK);
    c.rect(26, 18, 3, 1, DARK);
    c.set(28, 18, DARK_HI);
}

fn blush(c: &mut Canvas) {
    c.rect(4, 10, 2, 1, PINK_SOFT);
    c.rect(22, 10, 2, 1, PINK_SOFT);
}

fn eyes_happy(c: &mut Canvas) {
    // sinistro
    c.set(7, 8, CARD);
    c.set(8, 8, CARD);
    c.set(6, 9, CARD);
    c.set(9, 9, CARD);
    // destro (specchiato)
    c.set(19, 8, CARD);
    c.set(20, 8, CARD);
    c.set(18, 9, CARD);
    c.set(21, 9, CARD);
}

fn eyes_open_at(c: &mut Canvas, top: i32) {
    for base in [6, 19] {
        c.rect(base, top, 3, 1, CARD);
        c.rect(base, top + 2, 3, 1, CARD);
        c.set(base, top + 1, CARD);
        c.set(base + 2, top + 1, CARD);
    }
}

fn eyes_sad(c: &mut Canvas) {
    for (x, y) in [
        (6, 7),
        (7, 7),
        (7, 8),
        (8, 8),
        (8, 9),
        (9, 9),
        (21, 7),
        (20, 7),
        (20, 8),
        (19, 8),
        (19, 9),
        (18, 9),
    ] {
        c.set(x, y, CARD);
    }
}

fn mouth_w(c: &mut Canvas) {
    c.set(12, 10, CARD);
    c.set(14, 10, CARD);
    c.set(16, 10, CARD);
    c.set(13, 11, CARD);
    c.set(15, 11, CARD);
}

fn mouth_o(c: &mut Canvas) {
    c.rect(13, 10, 2, 2, CARD);
}

fn mouth_flat(c: &mut Canvas) {
    c.rect(13, 11, 2, 1, CARD);
}

fn mouth_frown(c: &mut Canvas) {
    c.set(13, 11, CARD);
    c.set(14, 11, CARD);
    c.set(12, 12, CARD);
    c.set(15, 12, CARD);
}

fn draw_thought_bubbles(c: &mut Canvas, cyc: usize) {
    let bob = ((cyc / 4) % 2) as i32;
    let pulse = (cyc / 3) % 2;
    // piccola bolla vicino alla testa
    c.rect(25, 10, 2, 2, PINK_SOFT);
    // bolla media
    c.rect(27, 6 + 0, 3, 1, PURPLE);
    c.rect(26, 7, 5, 2, PURPLE);
    c.rect(27, 9, 3, 1, PURPLE);
    c.rect(27, 7, 2, 1, PURPLE_HI);
    // bolla grande
    let y0 = 1 + bob;
    c.rect(30, y0, 5, 1, PINK);
    c.rect(29, y0 + 1, 7, 3, PINK);
    c.rect(30, y0 + 4, 5, 1, PINK);
    c.rect(30, y0 + 1, 2, 1, PINK_HI);
    if pulse == 0 {
        c.set(34, y0 + 4, PINK_SOFT);
    } else {
        c.set(29, y0 + 3, PINK_SOFT);
        c.set(35, y0 + 1, PINK_SOFT);
    }
    // scintilla interna
    c.set(32 + (pulse as i32), y0 + 2, CARD);
}

fn draw_laptop(c: &mut Canvas, typ: usize) {
    // coperchio
    c.rect(25, 11, 10, 7, LAPTOP);
    for (x, y) in [(25, 11), (34, 11), (25, 17), (34, 17)] {
        c.set(x, y, CARD);
    }
    c.rect(26, 11, 8, 1, LAPTOP_HI);
    // schermo
    c.rect(26, 12, 8, 5, SCREEN);
    // base
    c.rect(23, 18, 11, 2, LAPTOP);
    c.rect(23, 18, 11, 1, LAPTOP_HI);
    c.rect(24, 19, 10, 1, LAPTOP_LO);
    // righe di codice animate
    match typ {
        0 => {
            c.rect(27, 12, 3, 1, PURPLE_HI);
            c.set(30, 12, PINK);
        }
        1 => {
            c.rect(27, 12, 5, 1, PURPLE_HI);
            c.rect(27, 13, 2, 1, MINT);
            c.set(29, 13, PINK);
        }
        2 => {
            c.rect(27, 12, 4, 1, PINK);
            c.rect(27, 13, 6, 1, PURPLE_HI);
            c.rect(27, 14, 1, 1, GOLD);
            c.set(28, 14, PINK);
        }
        _ => {
            c.rect(27, 12, 6, 1, PURPLE_HI);
            c.rect(27, 13, 5, 1, MINT);
            c.rect(27, 14, 3, 1, GOLD);
            c.rect(27, 15, 4, 1, PINK);
            c.set(31, 15, WHITE);
        }
    }
}

fn draw_terminal(c: &mut Canvas, scroll: usize) {
    c.rect(25, 11, 10, 7, MIDNIGHT);
    for (x, y) in [(25, 11), (34, 11), (25, 17), (34, 17)] {
        c.set(x, y, CARD);
    }
    // barra del titolo
    c.rect(26, 11, 8, 1, PINK);
    c.set(27, 11, CARD);
    c.set(29, 11, CARD);
    // schermo
    c.rect(26, 12, 8, 5, SCREEN);
    let lens = [5isize, 3, 6, 4, 2, 5];
    let colors = [MINT, PURPLE_HI, PINK, GOLD, PURPLE_HI, PINK_SOFT];
    for r in 0..5 {
        let k = (r + scroll) % 6;
        let len = lens[k];
        let color = colors[k];
        c.rect(27, 12 + r as i32, len as i32, 1, color);
    }
    // cursore lampeggiante in basso
    if scroll % 2 == 0 {
        c.rect(33, 16, 1, 1, WHITE);
    }
}

fn draw_spinner(c: &mut Canvas, phase: usize) {
    let dots: [(i32, i32); 8] = [
        (31, 1),
        (33, 2),
        (34, 4),
        (33, 6),
        (31, 7),
        (29, 6),
        (28, 4),
        (29, 2),
    ];
    for (i, (x, y)) in dots.iter().enumerate() {
        let d = (i + 8 - phase) % 8;
        let color = match d {
            0 => PINK,
            1 => PURPLE,
            2 => PURPLE_SOFT,
            _ => SPIN_IDLE,
        };
        c.rect(*x, *y, 2, 2, color);
    }
    // centro: piccola stella
    c.set(31, 4, LAPTOP);
    c.set(32, 4, LAPTOP);
    c.set(31, 5, LAPTOP);
    c.set(32, 5, LAPTOP);
}

fn draw_star(c: &mut Canvas, cx: i32, cy: i32, r: i32, color: Rgb) {
    c.set(cx, cy, color);
    for d in 1..=r {
        c.set(cx - d, cy, color);
        c.set(cx + d, cy, color);
        c.set(cx, cy - d, color);
        c.set(cx, cy + d, color);
    }
    if r >= 2 {
        let diag = color_mix(color, CARD, 0.45);
        c.set(cx - 1, cy - 1, diag);
        c.set(cx + 1, cy - 1, diag);
        c.set(cx - 1, cy + 1, diag);
        c.set(cx + 1, cy + 1, diag);
    }
}

fn color_mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    (
        (a.0 as f32 * (1.0 - t) + b.0 as f32 * t) as u8,
        (a.1 as f32 * (1.0 - t) + b.1 as f32 * t) as u8,
        (a.2 as f32 * (1.0 - t) + b.2 as f32 * t) as u8,
    )
}

fn draw_sparkles(c: &mut Canvas, cyc: usize) {
    let stars: [(i32, i32, i32, Rgb); 5] = [
        (2, 3, 2, GOLD),
        (32, 2, 2, PINK),
        (31, 8, 2, PURPLE),
        (2, 9, 1, PINK),
        (32, 14, 1, GOLD),
    ];
    let flip = (cyc / 4) % 2;
    for (idx, (cx, cy, r, color)) in stars.iter().enumerate() {
        let phase = (flip + idx as usize) % 2;
        let radius = if phase == 0 { *r } else { (*r - 1).max(1) };
        draw_star(c, *cx, *cy, radius, *color);
        if phase == 1 {
            c.set(*cx, *cy, WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_states_render_and_animate() {
        for state in [
            MascotState::Idle,
            MascotState::Thinking,
            MascotState::Writing,
            MascotState::Working,
            MascotState::Happy,
            MascotState::Error,
        ] {
            let mut k = Kimih::new();
            k.set_state(state);
            assert_eq!(k.state, state);
            let a = k.build_canvas();
            let drawn = a.px.iter().filter(|p| p.is_some()).count();
            assert!(drawn > 300, "stato {:?} troppo vuoto: {drawn}", state);
            // Ogni stato deve cambiare almeno una volta lungo il proprio ciclo di animazione.
            let mut animated = false;
            for _ in 0..40 {
                k.tick();
                let b = k.build_canvas();
                let diff = a.px.iter().zip(b.px.iter()).filter(|(x, y)| x != y).count();
                if diff > 0 {
                    animated = true;
                    break;
                }
            }
            assert!(animated, "stato {:?} non animato", state);
        }
    }

    #[test]
    fn mini_faces_differ() {
        let mut k = Kimih::new();
        assert_eq!(k.mini_face(), "(=^.^=)");
        k.set_state(MascotState::Happy);
        assert!(k.mini_face().contains("✧"));
        k.set_state(MascotState::Thinking);
        let f0 = k.mini_face();
        k.tick();
        k.tick();
        k.tick();
        k.tick();
        let f1 = k.mini_face();
        assert_ne!(f0, f1);
    }
}
