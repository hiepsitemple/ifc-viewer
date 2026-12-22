//! Các bảng giao diện: thanh trên, cây cấu trúc, bộ lọc, NAS, thuộc tính, mặt cắt.

use std::collections::BTreeMap;

use egui::{Color32, RichText};
use ifc_core::{ElementIndex, PropertySetKind};

use crate::app::{join_remote, plugin_ui, LeftTab, ViewerApp};
use crate::section::{Axis, SectionMode};

/// Số phần tử tối đa hiển thị trong một nhóm của cây (tránh chậm với mô hình rất lớn).
const MAX_ROWS_PER_GROUP: usize = 2000;

pub fn top_bar(app: &mut ViewerApp, root: &mut egui::Ui) {
    egui::Panel::top("top").show(root, |ui| {
        ui.horizontal(|ui| {
            ui.toggle_value(&mut app.show_left, "📋").on_hover_text("Hiện/ẩn bảng trái");
            ui.separator();
            if ui.button("📂 Mở file").on_hover_text("Mở file .ifc trên máy (hoặc kéo thả vào cửa sổ)").clicked() {
                app.io.pick_ifc(false);
            }
            if ui.button("🗄 NAS").on_hover_text("Danh sách file trên NAS").clicked() {
                app.show_left = true;
                app.left_tab = LeftTab::Server;
                app.connect_server();
            }
            ui.separator();
            let has_scene = app.scene.is_some();
            if ui.add_enabled(has_scene, egui::Button::new("🔍 Vừa khung")).on_hover_text("Phím F").clicked() {
                app.fit_view();
            }
            if ui.add_enabled(has_scene, egui::Button::new("👁 Hiện tất cả")).on_hover_text("Shift+H").clicked() {
                if let Some(s) = &mut app.scene {
                    s.show_all();
                }
            }
            ui.separator();
            let cut = egui::Button::selectable(app.cut_tool, "✂ Kéo cắt");
            if ui
                .add_enabled(has_scene, cut)
                .on_hover_text("Bấm lên một bề mặt trong khung 3D để đặt mặt cắt tại đó, rồi kéo tay nắm để dịch")
                .clicked()
            {
                app.cut_tool = !app.cut_tool;
            }
            if ui.add_enabled(has_scene, egui::Button::new("📊 Xuất Excel")).on_hover_text("Chọn phần tử và thuộc tính để xuất ra file Excel").clicked() {
                app.export.open = true;
            }
            ui.separator();
            if let Some(scene) = &app.scene {
                ui.label(RichText::new(&scene.name).strong());
                ui.weak(&scene.model.schema);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut app.show_right, "Thuộc tính");
            });
        });
    });
}

pub fn status_bar(app: &mut ViewerApp, root: &mut egui::Ui) {
    egui::Panel::bottom("status").show(root, |ui| {
        ui.horizontal(|ui| {
            if let Some(job) = &app.loading {
                ui.spinner();
                ui.add(egui::ProgressBar::new(job.fraction).desired_width(220.0).show_percentage());
                ui.label(format!("{}: {}", job.name, job.text));
            } else if let Some(s) = &app.scene {
                ui.label(format!(
                    "{} phần tử · {} tam giác",
                    s.model.elements.len(),
                    s.geometry.triangle_count()
                ));
                if !s.geometry.failures.is_empty() {
                    ui.colored_label(Color32::from_rgb(200, 120, 0), format!("⚠ {} lỗi hình học", s.geometry.failures.len()))
                        .on_hover_text(
                            s.geometry
                                .failures
                                .iter()
                                .take(15)
                                .map(|(i, m)| format!("{}: {m}", s.model.element(*i).label()))
                                .collect::<Vec<_>>()
                                .join("\n"),
                        );
                }
            }
            if let Some((msg, err)) = app.messages.last() {
                ui.separator();
                let color = if *err { Color32::from_rgb(190, 40, 40) } else { Color32::from_rgb(40, 120, 60) };
                ui.colored_label(color, msg);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(format!("GPU: {}", app.backend));
                ui.weak("Chuột trái: xoay · Phải/Shift: dời · Lăn: zoom · F: vừa khung · H: ẩn · I: cô lập");
            });
        });
    });
}

pub fn left_panel(app: &mut ViewerApp, root: &mut egui::Ui) {
    egui::Panel::left("left").default_size(300.0).resizable(true).show(root, |ui| {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut app.left_tab, LeftTab::Tree, "🌳 Cấu trúc");
            ui.selectable_value(&mut app.left_tab, LeftTab::Filters, "⏷ Bộ lọc");
            ui.selectable_value(&mut app.left_tab, LeftTab::Server, "🗄 NAS");
        });
        ui.separator();
        match app.left_tab {
            LeftTab::Tree => tree_tab(app, ui),
            LeftTab::Filters => filters_tab(app, ui),
            LeftTab::Server => server_tab(app, ui),
        }
    });
}

// ---------------------------------------------------------------------------
// Cây cấu trúc
// ---------------------------------------------------------------------------

enum TreeAction {
    Select(ElementIndex),
    ToggleHidden(ElementIndex),
    Isolate(ElementIndex),
}

fn tree_tab(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let Some(scene) = &app.scene else {
        ui.weak("Chưa mở mô hình.");
        return;
    };
    let reveal_path: Vec<ElementIndex> = app.reveal.map(|r| scene.ancestors(r)).unwrap_or_default();
    let mut actions = Vec::new();
    egui::ScrollArea::both().auto_shrink([false; 2]).show(ui, |ui| {
        for &root in &scene.model.roots {
            tree_node(ui, scene, root, app.reveal, &reveal_path, &mut actions);
        }
    });
    app.reveal = None;
    for a in actions {
        match a {
            TreeAction::Select(e) => app.set_selection(Some(e)),
            TreeAction::ToggleHidden(e) => {
                if let Some(s) = &mut app.scene {
                    let el = s.model.element(e);
                    if el.ifc_type == "IfcBuildingStorey" {
                        if !s.hidden_storeys.remove(&e) {
                            s.hidden_storeys.insert(e);
                        }
                    } else {
                        for d in s.model.descendants(e) {
                            if !s.hidden_elements.remove(&d) {
                                s.hidden_elements.insert(d);
                            }
                        }
                    }
                    s.touch();
                }
            }
            TreeAction::Isolate(e) => {
                if let Some(s) = &mut app.scene {
                    s.isolate(e);
                }
                app.set_selection(Some(e));
                app.fit_view();
            }
        }
    }
}

fn tree_node(
    ui: &mut egui::Ui,
    scene: &crate::scene::Scene,
    e: ElementIndex,
    reveal: Option<ElementIndex>,
    reveal_path: &[ElementIndex],
    actions: &mut Vec<TreeAction>,
) {
    let el = scene.model.element(e);
    if el.children.is_empty() {
        element_row(ui, scene, e, reveal, actions);
        return;
    }
    let id = ui.make_persistent_id(("tree", e));
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, el.is_spatial && el.ifc_type != "IfcBuildingStorey");
    if reveal_path.contains(&e) {
        state.set_open(true);
    }
    state
        .show_header(ui, |ui| element_row(ui, scene, e, reveal, actions))
        .body(|ui| {
            // Phần tử không gian con trước, rồi cấu kiện gom theo loại.
            let mut groups: BTreeMap<&str, Vec<ElementIndex>> = BTreeMap::new();
            for &c in &el.children {
                let ce = scene.model.element(c);
                if ce.is_spatial || !ce.children.is_empty() {
                    tree_node(ui, scene, c, reveal, reveal_path, actions);
                } else {
                    groups.entry(ce.ifc_type.as_str()).or_default().push(c);
                }
            }
            for (ty, items) in groups {
                let gid = ui.make_persistent_id(("tree-type", e, ty));
                let mut gs = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), gid, false);
                if reveal.is_some_and(|r| items.contains(&r)) {
                    gs.set_open(true);
                }
                let visible = items.iter().filter(|&&i| scene.is_visible(i)).count();
                gs.show_header(ui, |ui| {
                    let text = format!("{ty} ({})", items.len());
                    ui.label(if visible == 0 { RichText::new(text).weak() } else { RichText::new(text) });
                })
                .body(|ui| {
                    for &c in items.iter().take(MAX_ROWS_PER_GROUP) {
                        element_row(ui, scene, c, reveal, actions);
                    }
                    if items.len() > MAX_ROWS_PER_GROUP {
                        ui.weak(format!("… và {} phần tử nữa", items.len() - MAX_ROWS_PER_GROUP));
                    }
                });
            }
        });
}

fn element_row(
    ui: &mut egui::Ui,
    scene: &crate::scene::Scene,
    e: ElementIndex,
    reveal: Option<ElementIndex>,
    actions: &mut Vec<TreeAction>,
) {
    let el = scene.model.element(e);
    ui.horizontal(|ui| {
        let hidden = if el.ifc_type == "IfcBuildingStorey" {
            scene.hidden_storeys.contains(&e)
        } else {
            scene.hidden_elements.contains(&e)
        };
        let eye = if hidden { "◌" } else { "👁" };
        if ui.small_button(eye).on_hover_text("Ẩn/hiện").clicked() {
            actions.push(TreeAction::ToggleHidden(e));
        }
        let mut text = RichText::new(el.label());
        if el.is_spatial {
            text = text.strong();
        }
        if !scene.is_visible(e) && el.has_geometry {
            text = text.weak();
        }
        let selected = scene.selected == Some(e);
        let r = ui.selectable_label(selected, text).on_hover_text(format!("{} #{}", el.ifc_type, el.express_id));
        if reveal == Some(e) {
            r.scroll_to_me(Some(egui::Align::Center));
        }
        if r.clicked() {
            actions.push(TreeAction::Select(e));
        }
        r.context_menu(|ui| {
            if ui.button("Cô lập (I)").clicked() {
                actions.push(TreeAction::Isolate(e));
                ui.close();
            }
            if ui.button("Ẩn/hiện").clicked() {
                actions.push(TreeAction::ToggleHidden(e));
                ui.close();
            }
        });
    });
}

// ---------------------------------------------------------------------------
// Bộ lọc tầng / loại
// ---------------------------------------------------------------------------

fn filters_tab(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let Some(scene) = &mut app.scene else {
        ui.weak("Chưa mở mô hình.");
        return;
    };
    let mut changed = false;
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        ui.heading("Tầng");
        ui.horizontal(|ui| {
            if ui.small_button("Hiện tất cả").clicked() {
                scene.hidden_storeys.clear();
                changed = true;
            }
            if ui.small_button("Ẩn tất cả").clicked() {
                scene.hidden_storeys.extend(scene.model.storeys.iter().copied());
                changed = true;
            }
        });
        if scene.model.storeys.is_empty() {
            ui.weak("File không có IfcBuildingStorey.");
        }
        for &s in scene.model.storeys.iter().rev() {
            let el = scene.model.element(s);
            let mut on = !scene.hidden_storeys.contains(&s);
            let label = match el.elevation {
                Some(z) => format!("{}  (+{z})", el.label()),
                None => el.label(),
            };
            ui.horizontal(|ui| {
                if ui.checkbox(&mut on, label).changed() {
                    if on {
                        scene.hidden_storeys.remove(&s);
                    } else {
                        scene.hidden_storeys.insert(s);
                    }
                    changed = true;
                }
                if ui.small_button("chỉ tầng này").clicked() {
                    scene.hidden_storeys = scene.model.storeys.iter().copied().filter(|&x| x != s).collect();
                    changed = true;
                }
            });
        }
        ui.add_space(8.0);
        ui.heading("Loại đối tượng");
        ui.horizontal(|ui| {
            if ui.small_button("Hiện tất cả").clicked() {
                scene.hidden_types.clear();
                changed = true;
            }
            if ui.small_button("Ẩn tất cả").clicked() {
                scene.hidden_types.extend(scene.geometry_types.keys().cloned());
                changed = true;
            }
        });
        for (ty, n) in &scene.geometry_types {
            let mut on = !scene.hidden_types.contains(ty);
            if ui.checkbox(&mut on, format!("{ty} ({n})")).changed() {
                if on {
                    scene.hidden_types.remove(ty);
                } else {
                    scene.hidden_types.insert(ty.clone());
                }
                changed = true;
            }
        }
        if scene.isolated.is_some() {
            ui.add_space(8.0);
            if ui.button("Bỏ cô lập").clicked() {
                scene.isolated = None;
                changed = true;
            }
        }
    });
    if changed {
        scene.touch();
    }
}

// ---------------------------------------------------------------------------
// NAS
// ---------------------------------------------------------------------------

fn server_tab(app: &mut ViewerApp, ui: &mut egui::Ui) {
    egui::Grid::new("server-settings").num_columns(2).show(ui, |ui| {
        ui.label("Địa chỉ");
        ui.add(egui::TextEdit::singleline(&mut app.server.settings.base_url).desired_width(f32::INFINITY));
        ui.end_row();
        ui.label("Token");
        ui.add(egui::TextEdit::singleline(&mut app.server.settings.token).password(true).desired_width(f32::INFINITY));
        ui.end_row();
    });
    ui.horizontal(|ui| {
        if ui.button("🔄 Kết nối / làm mới").clicked() {
            app.connect_server();
        }
        if app.server.busy {
            ui.spinner();
        }
    });
    if !app.server.status.is_empty() {
        ui.weak(&app.server.status);
    }

    let upload_enabled = app.server.info.as_ref().is_some_and(|i| i.upload_enabled);
    if app.server.info.is_some() {
        ui.separator();
        ui.collapsing("⬆ Tải lên NAS", |ui| {
            if !upload_enabled {
                ui.weak("Server không bật upload (IFC_ENABLE_UPLOAD=false).");
                return;
            }
            ui.horizontal(|ui| {
                ui.label("Thư mục");
                ui.text_edit_singleline(&mut app.server.upload_dir);
            });
            ui.checkbox(&mut app.server.overwrite, "Ghi đè nếu đã có");
            if ui.button("Chọn file trên máy và tải lên…").clicked() {
                app.io.pick_ifc(true);
            }
            if let Some((name, bytes, remote)) = app.current_file.clone() {
                if remote.is_none() && ui.button(format!("Tải file đang mở ({name}) lên")).clicked() {
                    let path = join_remote(&app.server.upload_dir, &name);
                    app.start_upload(path, bytes.to_vec());
                }
            }
        });
    }

    ui.separator();
    ui.horizontal(|ui| {
        ui.label("🔍");
        ui.text_edit_singleline(&mut app.server.filter);
    });
    let filter = app.server.filter.to_lowercase();
    let mut open = None;
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        if app.server.files.is_empty() {
            ui.weak("Không có file .ifc nào (hoặc chưa kết nối).");
        }
        for f in app.server.files.iter().filter(|f| filter.is_empty() || f.path.to_lowercase().contains(&filter)) {
            let r = ui
                .selectable_label(false, format!("📄 {}", f.path))
                .on_hover_text(format!("{:.2} MB – bấm để mở", f.size as f64 / 1e6));
            if r.clicked() {
                open = Some(f.path.clone());
            }
        }
    });
    if let Some(path) = open {
        app.server.busy = true;
        app.server.status = format!("Đang tải {path}…");
        app.io.download(&app.server.settings, &path);
    }
}

// ---------------------------------------------------------------------------
// Bảng phải: mặt cắt, thuộc tính, plugin
// ---------------------------------------------------------------------------

pub fn right_panel(app: &mut ViewerApp, root: &mut egui::Ui) {
    egui::Panel::right("right").default_size(320.0).resizable(true).show(root, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let open = std::mem::take(&mut app.open_section_panel).then_some(true);
            egui::CollapsingHeader::new("✂ Mặt cắt").default_open(false).open(open).show(ui, |ui| section_ui(app, ui));
            ui.separator();
            properties_ui(app, ui);
            ui.separator();
            plugin_ui(app, ui);
        });
    });
}

fn section_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let Some(scene) = &app.scene else {
        ui.weak("Chưa mở mô hình.");
        return;
    };
    let b = scene.geometry.bounds;
    let mut kind = match app.section {
        SectionMode::Off => 0,
        SectionMode::Plane { .. } | SectionMode::Free { .. } => 1,
        SectionMode::Box { .. } => 2,
    };
    let cut = egui::Button::selectable(app.cut_tool, "✂ Kéo cắt: bấm lên bề mặt để đặt mặt cắt");
    if ui.add(cut).clicked() {
        app.cut_tool = !app.cut_tool;
    }
    ui.horizontal(|ui| {
        ui.radio_value(&mut kind, 0, "Tắt");
        ui.radio_value(&mut kind, 1, "Mặt phẳng");
        ui.radio_value(&mut kind, 2, "Hộp");
    });
    app.section = match (kind, app.section) {
        (0, _) => SectionMode::Off,
        (1, s @ (SectionMode::Plane { .. } | SectionMode::Free { .. })) | (2, s @ SectionMode::Box { .. }) => s,
        (1, _) => SectionMode::Plane { axis: Axis::Z, offset: b.center()[2], flip: false },
        _ => SectionMode::default_box(&b),
    };
    let pad = 0.01;
    if app.section != SectionMode::Off {
        ui.weak("Mẹo: kéo tay nắm tròn trong khung 3D để dịch mặt cắt.");
    }
    let mut align = None;
    match &mut app.section {
        SectionMode::Off => {}
        SectionMode::Free { point, normal } => {
            let n = glam::Vec3::from(*normal);
            ui.label(format!("Mặt cắt tự do, pháp tuyến ({:.2}, {:.2}, {:.2})", n.x, n.y, n.z));
            ui.horizontal(|ui| {
                if ui.button("Đảo chiều").clicked() {
                    *normal = (-n).to_array();
                }
                if ui.button("Căn theo trục gần nhất").clicked() {
                    let axis = crate::gizmo::nearest_axis(n);
                    let i = axis.index();
                    align = Some(SectionMode::Plane { axis, offset: point[i], flip: n[i] < 0.0 });
                }
            });
        }
        SectionMode::Plane { axis, offset, flip } => {
            egui::ComboBox::from_label("Trục")
                .selected_text(axis.label())
                .show_ui(ui, |ui| {
                    for a in [Axis::X, Axis::Y, Axis::Z] {
                        ui.selectable_value(axis, a, a.label());
                    }
                });
            let i = axis.index();
            *offset = offset.clamp(b.min[i] - pad, b.max[i] + pad);
            ui.add(egui::Slider::new(offset, (b.min[i] - pad)..=(b.max[i] + pad)).text("vị trí (m)"));
            ui.checkbox(flip, "Đảo chiều");
            if *axis == Axis::Z && !scene.model.storeys.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.weak("Cắt tại tầng:");
                    for &s in &scene.model.storeys {
                        let el = scene.model.element(s);
                        let sb = scene.bounds_of(s);
                        if sb.is_valid() && ui.small_button(el.label()).clicked() {
                            // Cắt ngang 1.2 m trên sàn tầng (như mặt bằng kiến trúc).
                            *offset = sb.min[2] + 1.2;
                            *flip = false;
                        }
                    }
                });
            }
        }
        SectionMode::Box { min, max } => {
            for (i, name) in ["X", "Y", "Z"].iter().enumerate() {
                ui.label(format!("Trục {name}"));
                let range = (b.min[i] - pad)..=(b.max[i] + pad);
                ui.add(egui::Slider::new(&mut min[i], range.clone()).text("từ"));
                ui.add(egui::Slider::new(&mut max[i], range).text("đến"));
                if min[i] > max[i] {
                    std::mem::swap(&mut min[i], &mut max[i]);
                }
            }
            if ui.button("Đặt lại hộp").clicked() {
                *min = b.min;
                *max = b.max;
            }
        }
    }
    if let Some(s) = align {
        app.section = s;
    }
}

fn properties_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    ui.heading("Thuộc tính");
    let Some(scene) = &app.scene else {
        ui.weak("Chưa mở mô hình.");
        return;
    };
    let Some(sel) = scene.selected else {
        ui.weak("Bấm vào một đối tượng trong khung 3D hoặc trong cây để xem thuộc tính.");
        return;
    };
    let m = &scene.model;
    let el = m.element(sel);
    let mut go_storey = None;
    egui::Grid::new("attrs").num_columns(2).striped(true).show(ui, |ui| {
        let mut row = |k: &str, v: String| {
            ui.label(RichText::new(k).weak());
            ui.add(egui::Label::new(v).wrap());
            ui.end_row();
        };
        row("Tên", el.name.clone().unwrap_or_else(|| "—".into()));
        row("Loại IFC", el.ifc_type.clone());
        row("GlobalId", el.global_id.clone());
        row("Express ID", format!("#{}", el.express_id));
        if let Some(t) = &el.object_type {
            row("ObjectType", t.clone());
        }
        if let Some(t) = &el.tag {
            row("Tag", t.clone());
        }
        if let Some(t) = &el.type_object {
            row("Type", format!("{} ({})", t.name.clone().unwrap_or_default(), t.ifc_type));
        }
        if let Some(z) = el.elevation {
            row("Cao độ", format!("{z}"));
        }
        if let Some(d) = &el.description {
            row("Mô tả", d.clone());
        }
        let b = scene.bounds_of(sel);
        if b.is_valid() {
            let s = b.size();
            row("Kích thước hộp bao", format!("{:.3} × {:.3} × {:.3} m", s[0], s[1], s[2]));
        }
    });
    if let Some(s) = el.storey {
        ui.horizontal(|ui| {
            ui.weak("Tầng:");
            if ui.link(m.element(s).label()).clicked() {
                go_storey = Some(s);
            }
        });
    }

    for pset in m.property_sets_of(sel) {
        let icon = match pset.kind {
            PropertySetKind::Properties => "📋",
            PropertySetKind::Quantities => "📐",
        };
        let title = if pset.from_type { format!("{icon} {} (Type)", pset.name) } else { format!("{icon} {}", pset.name) };
        egui::CollapsingHeader::new(title).id_salt(("pset", pset.express_id, pset.from_type)).default_open(true).show(ui, |ui| {
            egui::Grid::new(("pset-grid", pset.express_id, pset.from_type)).num_columns(2).striped(true).show(ui, |ui| {
                for p in &pset.properties {
                    ui.label(RichText::new(&p.name).weak());
                    let v = match &p.unit {
                        Some(u) => format!("{} {u}", p.value),
                        None => p.value.to_string(),
                    };
                    ui.add(egui::Label::new(v).wrap());
                    ui.end_row();
                }
            });
        });
    }
    if let Some(s) = go_storey {
        app.set_selection(Some(s));
        app.reveal = Some(s);
    }
}
