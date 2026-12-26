//! Vẽ lưới trục (`IfcGrid`) lên khung 3D: đường gạch chấm và vòng tròn ghi tên trục ở hai đầu.

use std::collections::BTreeSet;

use egui::{Color32, Pos2, Rect, Stroke};
use glam::{Mat4, Vec3, Vec4};

use crate::scene::Scene;

/// Bán kính vòng tên trục (điểm ảnh).
const BUBBLE: f32 = 11.0;

/// Đoạn thẳng trong không gian cắt (clip space), đã xén phần sau camera.
fn clip_segment(vp: &Mat4, rect: Rect, a: Vec3, b: Vec3) -> Option<(Pos2, Pos2)> {
    let mut ca = *vp * a.extend(1.0);
    let mut cb = *vp * b.extend(1.0);
    const NEAR: f32 = 1e-4;
    if ca.w < NEAR && cb.w < NEAR {
        return None;
    }
    let cut = |p: Vec4, q: Vec4| p + (q - p) * ((NEAR - p.w) / (q.w - p.w));
    if ca.w < NEAR {
        ca = cut(ca, cb);
    } else if cb.w < NEAR {
        cb = cut(cb, ca);
    }
    let to_screen = |c: Vec4| {
        let n = c.truncate() / c.w;
        Pos2::new(rect.left() + (n.x + 1.0) * 0.5 * rect.width(), rect.top() + (1.0 - n.y) * 0.5 * rect.height())
    };
    Some((to_screen(ca), to_screen(cb)))
}

fn dashed(painter: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke) {
    let len = a.distance(b);
    if !len.is_finite() || len > 20_000.0 {
        painter.line_segment([a, b], stroke);
        return;
    }
    // Gạch dài – chấm, như trục trong bản vẽ.
    let pattern = [14.0, 4.0, 2.0, 4.0];
    let dir = (b - a) / len.max(1e-3);
    let (mut t, mut i) = (0.0, 0);
    while t < len {
        let seg = pattern[i % 4];
        if i % 2 == 0 {
            painter.line_segment([a + dir * t, a + dir * (t + seg).min(len)], stroke);
        }
        t += seg;
        i += 1;
    }
}

/// Khoá cao độ của một đường trục (cm, toạ độ cảnh).
fn level_key(z: f32) -> i64 {
    (z as f64 * 100.0).round() as i64
}

/// Các cao độ có lưới trục: (khoá, cao độ thật theo file, mét), từ thấp lên cao.
pub fn levels(scene: &Scene) -> Vec<(i64, f64)> {
    let oz = scene.geometry.origin[2];
    let mut keys: Vec<i64> = scene.geometry.grid_lines.iter().filter(|l| !scene.in_hidden_file(l.element)).map(|l| level_key(l.start[2])).collect();
    keys.sort_unstable();
    keys.dedup();
    keys.into_iter().map(|k| (k, k as f64 / 100.0 + oz)).collect()
}

/// Cao độ đang hiện: lựa chọn của người dùng, hoặc mặc định một cao độ gần ±0.000 nhất.
pub fn shown_levels(scene: &Scene, chosen: &Option<BTreeSet<i64>>) -> BTreeSet<i64> {
    let all = levels(scene);
    if let Some(c) = chosen {
        if all.iter().any(|(k, _)| c.contains(k)) {
            return c.clone();
        }
    }
    all.iter()
        .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .map(|(k, _)| BTreeSet::from([*k]))
        .unwrap_or_default()
}

/// Danh sách tích chọn cao độ lưới trục (menu chuột phải của nút Lưới trục và của khung 3D).
pub fn level_menu(ui: &mut egui::Ui, scene: &Scene, chosen: &mut Option<BTreeSet<i64>>, show: &mut bool) {
    let all = levels(scene);
    if all.is_empty() {
        ui.weak(crate::i18n::tr("File không có lưới trục"));
        return;
    }
    let mut shown = shown_levels(scene, chosen);
    let mut changed = false;
    ui.weak(crate::i18n::tr("Cao độ hiện lưới trục:"));
    for (k, z) in all.iter().rev() {
        let mut on = shown.contains(k);
        if ui.checkbox(&mut on, format!("{z:+.3} m")).changed() {
            if on {
                shown.insert(*k);
            } else {
                shown.remove(k);
            }
            changed = true;
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        if ui.small_button(crate::i18n::tr("Tất cả")).clicked() {
            shown = all.iter().map(|(k, _)| *k).collect();
            changed = true;
        }
        if ui.small_button(crate::i18n::tr("Mặc định")).clicked() {
            *chosen = None;
            shown = shown_levels(scene, chosen);
            *show = true;
        }
    });
    if changed {
        *show = !shown.is_empty() || *show;
        *chosen = Some(shown);
    }
}

pub fn draw(painter: &egui::Painter, scene: &Scene, vp: &Mat4, rect: Rect, dark: bool, levels: &BTreeSet<i64>) {
    let lines: Vec<_> = scene.geometry.grid_lines.iter().filter(|l| levels.contains(&level_key(l.start[2]))).collect();
    if lines.is_empty() {
        return;
    }
    let line_color = if dark { Color32::from_rgba_unmultiplied(150, 190, 255, 150) } else { Color32::from_rgba_unmultiplied(40, 90, 170, 140) };
    let bubble_fill = if dark { Color32::from_rgb(30, 36, 48) } else { Color32::WHITE };
    let bubble_line = if dark { Color32::from_rgb(150, 190, 255) } else { Color32::from_rgb(40, 90, 170) };
    let painter = painter.with_clip_rect(rect);
    // Nhiều lưới cùng trục ở các cao độ khác nhau (Tekla xuất mỗi cao độ một lưới):
    // vẽ mọi đường, nhưng chỉ ghi tên ở lưới thấp nhất.
    let mut labelled: Vec<(&str, [f32; 2], [f32; 2], f32)> = Vec::new();
    for &l in &lines {
        if scene.in_hidden_file(l.element) {
            continue;
        }
        let key = (l.tag.as_str(), [l.start[0], l.start[1]], [l.end[0], l.end[1]]);
        match labelled.iter_mut().find(|k| k.0 == key.0 && near(k.1, key.1) && near(k.2, key.2)) {
            Some(k) => k.3 = k.3.min(l.start[2]),
            None => labelled.push((key.0, key.1, key.2, l.start[2])),
        }
    }
    let stroke = Stroke::new(1.0, line_color);
    for &l in &lines {
        if scene.in_hidden_file(l.element) {
            continue;
        }
        let (a, b) = (Vec3::from(l.start), Vec3::from(l.end));
        let Some((sa, sb)) = clip_segment(vp, rect, a, b) else { continue };
        dashed(&painter, sa, sb, stroke);
        let lowest = labelled
            .iter()
            .any(|k| k.0 == l.tag && near(k.1, [l.start[0], l.start[1]]) && near(k.2, [l.end[0], l.end[1]]) && k.3 == l.start[2]);
        if !lowest || l.tag.is_empty() {
            continue;
        }
        // Vòng tên trục nằm ngoài hai đầu mút, theo hướng của trục trên màn hình.
        let dir = (sb - sa).normalized();
        for (end, sign) in [(crate::gizmo::project(vp, rect, a), -1.0), (crate::gizmo::project(vp, rect, b), 1.0)] {
            let Some(p) = end else { continue };
            if !rect.expand(BUBBLE).contains(p) {
                continue;
            }
            let c = p + dir * sign * BUBBLE;
            painter.circle(c, BUBBLE, bubble_fill, Stroke::new(1.5, bubble_line));
            let size = if l.tag.chars().count() > 2 { 10.0 } else { 12.0 };
            painter.text(c, egui::Align2::CENTER_CENTER, &l.tag, egui::FontId::proportional(size), bubble_line);
        }
    }
}

fn near(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
}
