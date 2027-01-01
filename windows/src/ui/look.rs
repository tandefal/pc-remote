//! Внешний вид: цветной корпус с утопленным тёмным экраном, шрифты и рисование градиентов и графиков.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Mesh, Painter, Pos2, Rect, RichText, Shape, Stroke, StrokeKind,
    epaint::PathStroke, lerp, pos2, remap, vec2,
};
use std::{collections::BTreeMap, sync::Arc};

pub const LIGHT: Color32 = Color32::from_rgb(0xF4, 0xFB, 0xF9);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x8A);

#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    /// Корпус: верх (им же красится заголовок окна) и низ.
    pub case: [Color32; 2],
    /// Текст и кнопки на корпусе.
    pub ink: Color32,
    pub screen: Color32,
    /// Линии процессора, видеокарты и памяти.
    pub lines: [Color32; 3],
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const fn look(case: [u32; 2], ink: u32, screen: u32, lines: [u32; 3]) -> Look {
    Look { case: [rgb(case[0]), rgb(case[1])], ink: rgb(ink), screen: rgb(screen), lines: [rgb(lines[0]), rgb(lines[1]), rgb(lines[2])] }
}

/// Идентификаторы и названия общие с Android.
pub const LOOKS: [(&str, &str, Look); 6] = [
    ("mint", "Мята", look([0x86F8CC, 0x17C3BA], 0x04231F, 0x052220, [0x7DFFCB, 0x58D5FF, 0xE6FF70])),
    ("sky", "Небо", look([0x93DCFF, 0x4C91FF], 0x061B3A, 0x071A36, [0x86D2FF, 0x7DFFE0, 0xC0AEFF])),
    ("lavender", "Лаванда", look([0xD8C7FF, 0x9B7BFF], 0x1B0C3D, 0x180F36, [0xD3C0FF, 0xFF9FD8, 0x85DCFF])),
    ("rose", "Роза", look([0xFFBDD5, 0xFF6C95], 0x3A0719, 0x2A0B19, [0xFFA3C4, 0xFFCB73, 0xCDACFF])),
    ("amber", "Янтарь", look([0xFFDE85, 0xFF9844], 0x351503, 0x29140A, [0xFFD166, 0xFF9674, 0xBFF576])),
    ("silver", "Серебро", look([0xEDF2F8, 0xA8B8CB], 0x131C28, 0x131B26, [0xE2EAF4, 0x93CBFF, 0xA5F3D5])),
];

pub fn find(id: &str) -> Look {
    LOOKS.iter().find(|(known, ..)| *known == id).unwrap_or(&LOOKS[0]).2
}

impl Look {
    /// Шаг плавной перекраски корпуса.
    pub fn towards(&self, to: &Self, t: f32) -> Self {
        let mix = |a: Color32, b: Color32| a.lerp_to_gamma(b, t);
        Self {
            case: [mix(self.case[0], to.case[0]), mix(self.case[1], to.case[1])],
            ink: mix(self.ink, to.ink),
            screen: mix(self.screen, to.screen),
            lines: std::array::from_fn(|i| mix(self.lines[i], to.lines[i])),
        }
    }

    pub fn paint_case(&self, painter: &Painter, rect: Rect) {
        gradient(painter, rect, 0.0, self.case);
        // Блик на глянцевом пластике.
        glow(painter, pos2(rect.left() + rect.width() * 0.34, rect.top() + 84.0), vec2(rect.width() * 0.62, 260.0), Color32::from_white_alpha(104));
    }

    /// Экран, утопленный в корпус: тень сверху внутри и светлая кромка снизу.
    pub fn paint_screen(&self, painter: &Painter, rect: Rect, radius: f32) {
        let corner = CornerRadius::same(radius as u8);
        painter.rect_filled(rect.translate(vec2(0.0, 1.5)), corner, Color32::from_white_alpha(110));
        painter.rect_filled(rect, corner, self.screen);
        painter.rect_stroke(rect, corner, Stroke::new(1.0, Color32::from_black_alpha(90)), StrokeKind::Inside);
    }
}

/// Мягкое пятно света, плавно гаснущее к краю эллипса.
fn glow(painter: &Painter, center: Pos2, radius: egui::Vec2, color: Color32) {
    const RINGS: u32 = 12;
    const SECTORS: u32 = 48;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    for ring in 1..=RINGS {
        let r = ring as f32 / RINGS as f32;
        for sector in 0..SECTORS {
            let angle = sector as f32 / SECTORS as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(center + radius * r * vec2(angle.cos(), angle.sin()), color.gamma_multiply((1.0 - r * r).powi(2)));
        }
    }
    let at = |ring: u32, sector: u32| if ring == 0 { 0 } else { 1 + (ring - 1) * SECTORS + sector % SECTORS };
    for ring in 0..RINGS {
        for sector in 0..SECTORS {
            mesh.add_triangle(at(ring, sector), at(ring + 1, sector), at(ring + 1, sector + 1));
            if ring > 0 {
                mesh.add_triangle(at(ring, sector), at(ring, sector + 1), at(ring + 1, sector + 1));
            }
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// Вертикальный градиент в скруглённом прямоугольнике со сглаженным краем.
pub fn gradient(painter: &Painter, rect: Rect, radius: f32, colors: [Color32; 2]) {
    let color = |y: f32| colors[0].lerp_to_gamma(colors[1], remap(y, rect.y_range(), 0.0..=1.0).clamp(0.0, 1.0));
    let mut mesh = Mesh::default();
    if radius == 0.0 {
        for corner in [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()] {
            mesh.colored_vertex(corner, color(corner.y));
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(Shape::mesh(mesh));
        return;
    }
    let feather = 0.5 / painter.pixels_per_point();
    let inner = outline(rect.shrink(feather), radius - feather);
    let outer = outline(rect.expand(feather), radius + feather);
    let count = inner.len() as u32;
    for (inside, outside) in inner.iter().zip(&outer) {
        mesh.colored_vertex(*inside, color(inside.y));
        mesh.colored_vertex(*outside, Color32::TRANSPARENT);
    }
    for i in 0..count {
        let (a, b) = (i * 2, (i + 1) % count * 2);
        mesh.add_triangle(0, a, b);
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(a + 1, b + 1, b);
    }
    painter.add(Shape::mesh(mesh));
}

/// Рамка с тем же градиентом, что у корпуса.
pub fn gradient_frame(painter: &Painter, rect: Rect, radius: f32, width: f32, colors: [Color32; 2]) {
    let color = move |_: Rect, p: Pos2| colors[0].lerp_to_gamma(colors[1], remap(p.y, rect.y_range(), 0.0..=1.0).clamp(0.0, 1.0));
    painter.add(Shape::closed_line(outline(rect.shrink(width / 2.0), radius - width / 2.0), PathStroke::new_uv(width, color)));
}

fn outline(rect: Rect, radius: f32) -> Vec<Pos2> {
    const STEPS: u32 = 10;
    let core = rect.shrink(radius.min(rect.width() / 2.0).min(rect.height() / 2.0));
    let radius = core.left() - rect.left();
    [core.right_bottom(), core.left_bottom(), core.left_top(), core.right_top()]
        .into_iter()
        .enumerate()
        .flat_map(|(corner, center)| {
            (0..=STEPS).map(move |step| {
                let angle = (corner as f32 + step as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
                center + radius * vec2(angle.cos(), angle.sin())
            })
        })
        .collect()
}

/// Светящаяся осциллограмма. Точки заданы долями: `x` от старых к новым, `y` от нуля до единицы.
/// Разрыв в данных начинает новый отрезок.
pub fn oscillogram(painter: &Painter, rect: Rect, segments: &[Vec<Pos2>], color: Color32) {
    let painter = painter.with_clip_rect(rect.expand2(vec2(0.0, 6.0)).intersect(painter.clip_rect()));
    for segment in segments {
        let at = |p: Pos2| pos2(lerp(rect.x_range(), p.x), lerp(rect.bottom()..=rect.top(), p.y));
        let line: Vec<Pos2> = smooth(segment).into_iter().map(at).collect();
        let [first, _, ..] = line[..] else { continue };
        // К своему началу кривая растворяется, как след на экране осциллографа.
        let fade = move |x: f32| remap(x, first.x.max(rect.left())..=first.x.max(rect.left()) + rect.width() * 0.22, 0.0..=1.0).clamp(0.0, 1.0);
        let mut area = Mesh::default();
        for (i, point) in line.iter().enumerate() {
            let glow = color.gamma_multiply(fade(point.x) * (0.16 + 0.34 * remap(point.y, rect.bottom()..=rect.top(), 0.0..=1.0)));
            area.colored_vertex(*point, glow);
            area.colored_vertex(pos2(point.x, rect.bottom()), Color32::TRANSPARENT);
            if i > 0 {
                let next = i as u32 * 2;
                area.add_triangle(next - 2, next - 1, next);
                area.add_triangle(next - 1, next, next + 1);
            }
        }
        painter.add(Shape::mesh(area));
        for (width, strength) in [(9.0, 0.10), (5.0, 0.18), (2.0, 1.0)] {
            painter.line(line.clone(), PathStroke::new_uv(width, move |_, p| color.gamma_multiply(strength * fade(p.x))));
        }
    }
}

/// Монотонная кубическая интерполяция: сглаживает ломаную, не выдумывая пиков выше измеренных.
fn smooth(points: &[Pos2]) -> Vec<Pos2> {
    const STEPS: usize = 8;
    let slopes: Vec<f32> = points.windows(2).map(|p| (p[1].y - p[0].y) / (p[1].x - p[0].x).max(1e-6)).collect();
    let tangent = |i: usize| match (i.checked_sub(1).map(|i| slopes[i]), slopes.get(i)) {
        (Some(before), Some(&after)) if before * after > 0.0 => 2.0 * before * after / (before + after),
        _ => 0.0,
    };
    let mut out = Vec::with_capacity(points.len() * STEPS);
    for (i, pair) in points.windows(2).enumerate() {
        let width = pair[1].x - pair[0].x;
        let (from, to) = (tangent(i) * width, tangent(i + 1) * width);
        for step in 0..STEPS {
            let t = step as f32 / STEPS as f32;
            let (t2, t3) = (t * t, t * t * t);
            let y = (2.0 * t3 - 3.0 * t2 + 1.0) * pair[0].y + (t3 - 2.0 * t2 + t) * from + (3.0 * t2 - 2.0 * t3) * pair[1].y + (t3 - t2) * to;
            out.push(pos2(pair[0].x + t * width, y));
        }
    }
    out.extend(points.last());
    out
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn text(value: impl Into<String>, font: FontId, color: Color32) -> RichText {
    RichText::new(value).font(font).color(color)
}

pub mod icon {
    pub const PLUS: &str = "\u{e3d4}";
    pub const WIDGET: &str = "\u{e64c}";
    pub const PIN: &str = "\u{e3e2}";
    pub const UNPIN: &str = "\u{e3e4}";
    pub const CLOSE: &str = "\u{e4f6}";
    pub const DONE: &str = "\u{e184}";
    pub const WARNING: &str = "\u{e4e2}";
    pub const REFRESH: &str = "\u{e036}";
    pub const DOWNLOAD: &str = "\u{e20c}";
    pub const DOWN: &str = "\u{e136}";
}

/// Unbounded для имён и чисел, Onest для текста, Phosphor для значков.
/// Чего в них нет, например иероглифов в имени телефона, берётся из шрифтов Windows.
pub fn install_fonts(context: &egui::Context) {
    let mut fonts = FontDefinitions { font_data: BTreeMap::new(), families: BTreeMap::new() };
    let bundled: [(&str, &'static [u8]); 5] = [
        ("onest", include_bytes!("../../assets/onest-450.ttf")),
        ("onest-strong", include_bytes!("../../assets/onest-650.ttf")),
        ("unbounded", include_bytes!("../../assets/unbounded-600.ttf")),
        ("icons-bold", include_bytes!("../../assets/icons-bold.ttf")),
        ("icons-fill", include_bytes!("../../assets/icons-fill.ttf")),
    ];
    for (name, data) in bundled {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
    }
    let mut fallback = vec!["icons-bold".to_owned(), "icons-fill".to_owned()];
    let system = std::env::var_os("SystemRoot").map(|root| std::path::PathBuf::from(root).join("Fonts"));
    for name in ["segoeui.ttf", "seguisym.ttf"] {
        if let Some(data) = system.as_ref().and_then(|folder| std::fs::read(folder.join(name)).ok()) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(data)));
            fallback.push(name.into());
        }
    }
    let families = [
        (FontFamily::Proportional, "onest"),
        (FontFamily::Monospace, "onest"),
        (FontFamily::Name("strong".into()), "onest-strong"),
        (FontFamily::Name("display".into()), "unbounded"),
    ];
    for (family, name) in families {
        fonts.families.insert(family, std::iter::once(name.to_owned()).chain(fallback.clone()).collect());
    }
    context.set_fonts(fonts);
}
