//! Các bảng giao diện: thanh trên, cây cấu trúc, bộ lọc, NAS, thuộc tính, mặt cắt.

use crate::i18n::tr;
use std::collections::BTreeMap;

use egui::{Color32, RichText};
use ifc_core::{ElementIndex, PropertySetKind};

use crate::app::{plugin_ui, LeftTab, ViewerApp};
use crate::io::Pick;
use crate::section::{Axis, SectionMode};

/// Số phần tử tối đa hiển thị trong một nhóm của cây (tránh chậm với mô hình rất lớn).
const MAX_ROWS_PER_GROUP: usize = 2000;

pub fn top_bar(app: &mut ViewerApp, root: &mut egui::Ui) {
    egui::Panel::top("top").frame(crate::theme::bar_frame(true)).show(root, |ui| {
        ui.horizontal(|ui| {
            ui.toggle_value(&mut app.show_left, "\u{E198}").on_hover_text(tr("Hiện/ẩn bảng trái"));
            if app.server.settings.accounts && app.server.me.is_some() && (app.server.in_project || app.server.local_project.is_some()) {
                let name = app.server.project_name();
                if ui.button(format!("\u{E138} {name}")).on_hover_text(tr("Về danh sách dự án")).clicked() {
                    app.back_to_projects();
                }
            }
            ui.separator();
            if ui.button(crate::icons::rich(tr("📂 Mở file"))).on_hover_text(tr("Mở file .ifc trên máy (hoặc kéo thả vào cửa sổ)")).clicked() {
                app.io.pick_ifc(Pick::Open);
            }
            ui.separator();
            let has_scene = app.scene.is_some();
            if ui.add_enabled(has_scene, egui::Button::new(crate::icons::rich(tr("🔍 Vừa khung")))).on_hover_text(tr("Phím F")).clicked() {
                app.fit_view();
            }
            if ui.add_enabled(has_scene, egui::Button::new(crate::icons::rich(tr("👁 Hiện tất cả")))).on_hover_text("Shift+H").clicked() {
                if let Some(s) = &mut app.scene {
                    s.show_all();
                }
            }
            ui.separator();
            // Chế độ chọn: từng cấu kiện hay cả cụm lắp ghép.
            let by_assembly = app.prefs.select_assemblies;
            if ui
                .add_enabled(has_scene, egui::Button::selectable(!by_assembly, crate::icons::rich(tr("🧊 Cấu kiện"))))
                .on_hover_text(tr("Bấm / quét chọn từng cấu kiện rời"))
                .clicked()
            {
                app.prefs.select_assemblies = false;
            }
            if ui
                .add_enabled(has_scene, egui::Button::selectable(by_assembly, crate::icons::rich(tr("🧩 Assembly"))))
                .on_hover_text(tr("Bấm / quét chọn cả cụm lắp ghép (dầm + bản mã + bu lông…)"))
                .clicked()
            {
                app.prefs.select_assemblies = true;
            }
            ui.separator();
            projection_toggle(app, ui);
            let grid_lines = app.scene.as_ref().map_or(0, |s| s.geometry.grid_lines.len());
            let grid_hint = if grid_lines > 0 { trf!("Hiện / ẩn lưới trục ({n} trục)"; n = grid_lines) } else { tr("File không có lưới trục").to_owned() };
            let grid_btn = ui
                .add_enabled(grid_lines > 0, egui::Button::selectable(app.prefs.show_grid && grid_lines > 0, crate::icons::rich(tr("▦ Lưới trục"))))
                .on_hover_text(format!("{grid_hint}\n{}", tr("Chuột phải: chọn cao độ hiện lưới trục")))
                .on_disabled_hover_text(tr("File không có lưới trục"));
            if grid_btn.clicked() {
                app.prefs.show_grid = !app.prefs.show_grid;
            }
            if let Some(scene) = &app.scene {
                let (levels, show) = (&mut app.grid_levels, &mut app.prefs.show_grid);
                grid_btn.context_menu(|ui| crate::grid::level_menu(ui, scene, levels, show));
            }
            ui.separator();
            let cut = egui::Button::selectable(app.cut_tool, tr("✂ Kéo cắt"));
            if ui
                .add_enabled(has_scene, cut)
                .on_hover_text(tr("Bấm lên một bề mặt trong khung 3D để đặt mặt cắt tại đó, rồi kéo tay nắm để dịch"))
                .clicked()
            {
                app.cut_tool = !app.cut_tool;
                app.measure.tool = None;
            }
            measure_menu(app, ui, has_scene);
            ui.add_enabled_ui(has_scene, |ui| {
                ui.menu_button(crate::icons::rich(tr("📋 Phân tích ▾")), |ui| {
                    if ui
                        .button(crate::icons::rich(tr("🏗 Thống kê khối lượng")))
                        .on_hover_text(tr("Chiều dài, thể tích, khối lượng thép / bê tông theo profile, vật liệu, tầng…"))
                        .clicked()
                    {
                        app.quantity.open = true;
                        app.quantity.dirty = true;
                        ui.close();
                    }
                    if ui
                        .button(crate::icons::rich(tr("💥 Kiểm tra va chạm")))
                        .on_hover_text(tr("Tìm cấu kiện xuyên vào nhau giữa hai nhóm file / thư mục (ví dụ STR với MEP)"))
                        .clicked()
                    {
                        app.clash.open = true;
                        ui.close();
                    }
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut app.show_right, tr("Thuộc tính"));
            });
        });
    });
}

pub fn status_bar(app: &mut ViewerApp, root: &mut egui::Ui) {
    egui::Panel::bottom("status").frame(crate::theme::bar_frame(false)).show(root, |ui| {
        ui.horizontal(|ui| {
            if let Some(job) = &app.loading {
                ui.spinner();
                ui.add(egui::ProgressBar::new(job.fraction).desired_width(220.0).show_percentage());
                ui.label(format!("{}: {}", job.name, job.text));
            } else if let Some(s) = &app.scene {
                ui.label(trf!(
                    "{} phần tử · {} tam giác",
                    s.model.elements.len(),
                    s.geometry.triangle_count()));
                if !s.geometry.failures.is_empty() {
                    ui.colored_label(Color32::from_rgb(200, 120, 0), trf!("⚠ {} lỗi hình học", s.geometry.failures.len()))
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
                ui.add(egui::Label::new(egui::RichText::new(msg).color(color)).truncate());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                crate::account::language_combo(app, ui);
                ui.weak(format!("GPU: {}", app.backend));
                // Gợi ý phím tắt chỉ hiện khi còn chỗ, không đè lên thông báo.
                let hint = tr("Chuột phải: xoay · Giữa/Shift: dời · Lăn: zoom · Trái: chọn, kéo quét vùng (Ctrl: thêm) · F: vừa khung · H: ẩn · I: cô lập");
                let short = tr("Chuột phải: xoay · Lăn: zoom · F: vừa khung");
                let font = egui::TextStyle::Body.resolve(ui.style());
                let fits = |t: &str| ui.fonts_mut(|f| f.layout_no_wrap(t.to_owned(), font.clone(), Color32::GRAY).size().x) + 16.0 < ui.available_width();
                if fits(hint) {
                    ui.weak(hint);
                } else if fits(short) {
                    ui.weak(short).on_hover_text(hint);
                }
            });
        });
    });
}

pub fn left_panel(app: &mut ViewerApp, root: &mut egui::Ui) {
    egui::Panel::left("left-panel").default_size(340.0).min_size(260.0).max_size(440.0).resizable(true).frame(crate::theme::side_frame()).show(root, |ui| {
        // Tên file dài: cắt bớt (…) thay vì đẩy bảng rộng ra.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut app.left_tab, LeftTab::Tree, crate::icons::rich(tr("🌳 Cấu trúc")));
            ui.selectable_value(&mut app.left_tab, LeftTab::Filters, crate::icons::rich(tr("⏷ Bộ lọc")));
            ui.selectable_value(&mut app.left_tab, LeftTab::Server, crate::icons::rich(tr("🗄 Dự án")));
            let n = app.dir.files.len();
            let dir_label = if n > 0 { format!("\u{E24A} Directory ({n})") } else { "\u{E24A} Directory".to_owned() };
            ui.selectable_value(&mut app.left_tab, LeftTab::Directory, crate::icons::rich(&dir_label))
                .on_hover_text(tr("Xem nhiều file cùng lúc, xếp theo thư mục"));
            ui.selectable_value(&mut app.left_tab, LeftTab::Views, crate::icons::rich(tr("📷 View đã lưu")));
            let nn = app.notes.list(&app.dir.key()).len();
            let notes_label = if nn > 0 { trf!("📝 Ghi chú ({nn})"; nn = nn) } else { tr("📝 Ghi chú").to_owned() };
            ui.selectable_value(&mut app.left_tab, LeftTab::Notes, crate::icons::rich(&notes_label));
            ui.selectable_value(&mut app.left_tab, LeftTab::Export, crate::icons::rich(tr("📊 Xuất")))
                .on_hover_text(tr("Chọn phần tử và thuộc tính để xuất ra file Excel"));
            ui.selectable_value(&mut app.left_tab, LeftTab::Site, crate::icons::rich(tr("🏗 Công trường")))
                .on_hover_text(tr("Trạng thái lắp dựng và mô phỏng tiến độ 4D"));
            ui.selectable_value(&mut app.left_tab, LeftTab::Photos, crate::icons::rich(tr("🖼 Ảnh")))
                .on_hover_text(tr("Ảnh công trường của dự án (hiện trên dashboard công ty)"));
        });
        ui.separator();
        match app.left_tab {
            LeftTab::Tree => tree_tab(app, ui),
            LeftTab::Filters => filters_tab(app, ui),
            LeftTab::Server => server_tab(app, ui),
            LeftTab::Directory => {
                let loading = app.loading.as_ref().map(|j| {
                    let rest = app.load_queue.len();
                    let more = if rest > 0 { trf!(" (còn {rest} file chờ)"; rest = rest) } else { String::new() };
                    trf!("Đang nạp {}: {}{more}", j.name, j.text; more = more)
                });
                let can_delete = app.server.settings.accounts && app.can_write_remote();
                let root = directory_root(app);
                // Dự án trên server có thể không cho tải file xuống (Quản lý dự án đặt cho từng người).
                let s = &app.server;
                app.dir.no_download = s.settings.accounts
                    && s.in_project
                    && s.local_project.is_none()
                    && s.projects.iter().find(|p| p.id == s.settings.project).is_some_and(|p| !p.download);
                // Quyền theo thư mục (dự án trên server, không phải khách / dự án trong máy).
                let server_project = s.settings.accounts && s.in_project && s.local_project.is_none();
                app.dir.access = server_project.then(|| crate::directory::DirAccess { roles: s.folder_roles.clone(), base: s.role() });
                let manager = server_project && !s.is_guest() && !s.offline && s.role() == Some(api_types::Role::Manager);
                app.dir.can_manage_access = manager;
                let p = s.settings.project;
                if manager && app.folder_access.project != p {
                    app.refresh_folder_grants(p);
                }
                app.dir.locked = if manager && app.folder_access.project == p {
                    app.folder_access.grants.iter().map(|g| g.folder).collect()
                } else {
                    Default::default()
                };
                // Con mắt "một phần": file đang hiện nhưng có cấu kiện bị ẩn.
                app.dir.partial_files = match &app.scene {
                    Some(scene) => app
                        .dir
                        .loaded()
                        .filter(|f| f.visible)
                        .filter(|f| f.part.as_ref().is_some_and(|p| scene.range_partly_hidden(&p.elements)))
                        .map(|f| f.id)
                        .collect(),
                    None => Default::default(),
                };
                let actions = crate::directory::directory_ui(ui, &mut app.dir, &root, loading, can_delete);
                app.dir_actions.extend(actions);
            }
            LeftTab::Views => app.views_tab(ui),
            LeftTab::Notes => notes_tab(app, ui),
            LeftTab::Site => crate::site::site_tab(app, ui),
            LeftTab::Photos => crate::photos::photos_tab(app, ui),
            LeftTab::Export => match app.scene.as_ref() {
                Some(scene) => app.export.panel(ui, scene, &app.io),
                None => {
                    ui.add_space(8.0);
                    ui.weak(tr("Mở một mô hình để xuất dữ liệu."));
                }
            },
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
        ui.weak(tr("Chưa mở mô hình."));
        return;
    };
    let reveal_path: Vec<ElementIndex> = app.reveal.map(|r| scene.ancestors(r)).unwrap_or_default();
    let mut actions = Vec::new();
    egui::ScrollArea::both().auto_shrink([false; 2]).show(ui, |ui| {
        if app.dir.files.len() <= 1 {
            for &root in &scene.model.roots {
                tree_node(ui, scene, root, app.reveal, &reveal_path, &mut actions);
            }
            return;
        }
        // Nhiều file: mỗi file một nhánh gốc.
        for f in &app.dir.files {
            let Some(part) = &f.part else { continue };
            let reveal_here = app.reveal.is_some_and(|r| part.contains(r));
            let mut text = RichText::new(format!("\u{E23A} {}", f.display())).strong();
            if !app.dir.is_shown(f) {
                text = text.color(Color32::from_gray(150));
            }
            egui::CollapsingHeader::new(text)
                .id_salt(("tree-file", f.id))
                .default_open(true)
                .open(reveal_here.then_some(true))
                .show(ui, |ui| {
                    for &root in scene.model.roots.iter().filter(|r| part.contains(**r)) {
                        tree_node(ui, scene, root, app.reveal, &reveal_path, &mut actions);
                    }
                });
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
                        ui.weak(trf!("… và {} phần tử nữa", items.len() - MAX_ROWS_PER_GROUP));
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
        let eye = if hidden { "◌" } else { "\u{E220}" };
        if ui.small_button(eye).on_hover_text(tr("Ẩn/hiện")).clicked() {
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
            if ui.button(tr("Cô lập (I)")).clicked() {
                actions.push(TreeAction::Isolate(e));
                ui.close();
            }
            if ui.button(tr("Ẩn/hiện")).clicked() {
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
        ui.weak(tr("Chưa mở mô hình."));
        return;
    };
    let mut changed = false;
    let type_colors = &app.type_colors;
    let type_alpha = &app.type_transparency;
    let mut color_change: Option<(String, Option<[u8; 3]>)> = None;
    let mut alpha_change: Option<(String, Option<u8>)> = None;
    let mut filter_action = None;
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        egui::CollapsingHeader::new(RichText::new(tr("🔎 Lọc theo thuộc tính")).heading()).default_open(true).show(ui, |ui| {
            ui.weak(tr("Chọn thuộc tính (Tên, Profile, Vật liệu, Pset…), tick giá trị hoặc gõ chữ cần chứa."));
            filter_action = app.prop_filter.ui(ui, &scene.model);
        });
        ui.add_space(6.0);
        egui::CollapsingHeader::new(RichText::new(tr("🎨 Tô màu theo thuộc tính")).heading()).default_open(false).show(ui, |ui| {
            ui.weak(tr("Mỗi giá trị của thuộc tính (Phase, Profile, Vật liệu, Tầng…) một màu, kèm bảng chú thích trong khung nhìn. Thuộc tính dạng số tô theo dải màu."));
            let keys = app.prop_filter.keys(&scene.model).to_vec();
            if let Some(a) = app.color_by.ui(ui, &scene.model, &keys) {
                filter_action = Some(a);
            }
        });
        ui.add_space(6.0);
        egui::CollapsingHeader::new(RichText::new(tr("📋 Lọc theo danh sách")).heading()).default_open(false).show(ui, |ui| {
            ui.weak(tr("Dán hoặc mở file Excel/CSV danh sách cấu kiện (Tag, Tên, GlobalId, Profile…), rồi lọc và tô màu theo danh sách. Có cột nhóm thì mỗi nhóm một màu."));
            let keys = app.prop_filter.keys(&scene.model).to_vec();
            if let Some(a) = app.list_filter.ui(ui, &scene.model, &keys, &app.io) {
                filter_action = Some(a);
            }
        });
        ui.add_space(8.0);
        ui.heading(tr("Tầng"));
        ui.horizontal(|ui| {
            if ui.small_button(tr("Hiện tất cả")).clicked() {
                scene.hidden_storeys.clear();
                changed = true;
            }
            if ui.small_button(tr("Ẩn tất cả")).clicked() {
                scene.hidden_storeys.extend(scene.model.storeys.iter().copied());
                changed = true;
            }
        });
        if scene.model.storeys.is_empty() {
            ui.weak(tr("File không có IfcBuildingStorey."));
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
                if ui.small_button(tr("chỉ tầng này")).clicked() {
                    scene.hidden_storeys = scene.model.storeys.iter().copied().filter(|&x| x != s).collect();
                    changed = true;
                }
            });
        }
        ui.add_space(8.0);
        ui.heading(tr("Loại đối tượng"));
        ui.horizontal(|ui| {
            if ui.small_button(tr("Hiện tất cả")).clicked() {
                scene.hidden_types.clear();
                changed = true;
            }
            if ui.small_button(tr("Ẩn tất cả")).clicked() {
                scene.hidden_types.extend(scene.geometry_types.keys().cloned());
                changed = true;
            }
        });
        ui.weak(tr("🎨: đặt màu hiển thị cho cả loại"));
        for (ty, n) in &scene.geometry_types {
            ui.horizontal(|ui| {
                let mut on = !scene.hidden_types.contains(ty);
                if ui.checkbox(&mut on, format!("{ty} ({n})")).changed() {
                    if on {
                        scene.hidden_types.remove(ty);
                    } else {
                        scene.hidden_types.insert(ty.clone());
                    }
                    changed = true;
                }
                // Màu + độ trong suốt cho cả loại.
                let cur = type_colors.get(ty).copied();
                let alpha = type_alpha.get(ty).copied().filter(|t| *t > 0);
                if let Some(c) = cur {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle(r.center(), 5.0, Color32::from_rgb(c[0], c[1], c[2]), egui::Stroke::new(1.0, Color32::from_gray(90)));
                }
                let label = match alpha {
                    Some(t) => format!("\u{E6C8} ◌{t}%"),
                    None => "\u{E6C8}".to_owned(),
                };
                let edit = crate::app::color_menu(ui, &label, cur.or(Some(default_color(ty))).filter(|_| cur.is_some()), alpha);
                if let Some(c) = edit.color {
                    color_change = Some((ty.clone(), c));
                }
                if let Some(t) = edit.transparency {
                    alpha_change = Some((ty.clone(), t));
                }
            });
        }
        if scene.isolated.is_some() {
            ui.add_space(8.0);
            if ui.button(tr("Bỏ cô lập")).clicked() {
                scene.isolated = None;
                changed = true;
            }
        }
    });
    if let Some(a) = filter_action {
        use crate::filter::FilterAction;
        match a {
            FilterAction::Isolate(list) => scene.isolated = Some(list.into_iter().collect()),
            FilterAction::Hide(list) => scene.hidden_elements.extend(list),
            FilterAction::GhostOthers(list) => {
                let keep: rustc_hash::FxHashSet<ElementIndex> = list.into_iter().collect();
                scene.element_transparency = (0..scene.model.elements.len() as ElementIndex)
                    .filter(|i| !keep.contains(i))
                    .map(|i| (i, crate::app::GHOST))
                    .collect();
            }
            FilterAction::Color(list, c) => {
                for e in list {
                    scene.element_colors.insert(e, c);
                }
            }
            FilterAction::Recolor(groups) => {
                scene.element_colors.clear();
                for (list, c) in groups {
                    for e in list {
                        scene.element_colors.insert(e, c);
                    }
                }
            }
            FilterAction::ColorGroups(groups) => {
                for (list, c) in groups {
                    for e in list {
                        scene.element_colors.insert(e, c);
                    }
                }
            }
            FilterAction::Select(list) => scene.select_many(list, false),
            FilterAction::ClearColors => scene.element_colors.clear(),
            FilterAction::Reset => {
                scene.show_all();
                scene.element_transparency.clear();
            }
        }
        changed = true;
    }
    if changed {
        scene.touch();
    }
    if let Some((t, c)) = color_change {
        match c {
            Some(c) => app.type_colors.insert(t, c),
            None => app.type_colors.remove(&t),
        };
        app.apply_type_colors();
    }
    if let Some((t, a)) = alpha_change {
        match a {
            Some(a) => app.type_transparency.insert(t, a),
            None => app.type_transparency.remove(&t),
        };
        app.apply_type_colors();
    }
}

/// Màu gợi ý ban đầu cho một loại (ổn định theo tên loại).
fn default_color(ty: &str) -> [u8; 3] {
    const PALETTE: [[u8; 3]; 8] =
        [[231, 76, 60], [52, 152, 219], [46, 204, 113], [241, 196, 15], [155, 89, 182], [230, 126, 34], [26, 188, 156], [149, 165, 166]];
    let h = ty.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    PALETTE[h as usize % PALETTE.len()]
}

// ---------------------------------------------------------------------------
// NAS
// ---------------------------------------------------------------------------

/// Ô tên đăng nhập + mật khẩu. Trả về true khi vừa gửi đăng nhập.
pub(crate) fn login_form(app: &mut ViewerApp, ui: &mut egui::Ui) -> bool {
    let mut submit = false;
    egui::Grid::new(ui.scope_id().with("login")).num_columns(2).show(ui, |ui| {
        ui.label(tr("Tên đăng nhập"));
        let r = ui.add(egui::TextEdit::singleline(&mut app.server.login_user).desired_width(180.0));
        if app.server.login_user.is_empty() && !ui.ctx().memory(|m| m.focused().is_some()) {
            r.request_focus();
        }
        ui.end_row();
        ui.label(tr("Mật khẩu"));
        let r = ui.add(egui::TextEdit::singleline(&mut app.server.login_password).password(true).desired_width(180.0));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            submit = true;
        }
        ui.end_row();
    });
    if !app.server.login_error.is_empty() {
        ui.colored_label(ui.visuals().error_fg_color, &app.server.login_error);
    }
    let ok = !app.server.login_user.trim().is_empty() && !app.server.login_password.is_empty();
    ui.horizontal(|ui| {
        if ui.add_enabled(ok && !app.server.busy, egui::Button::new(tr("Đăng nhập"))).clicked() {
            submit = true;
        }
        if app.server.busy {
            ui.spinner();
        }
    });
    if submit && ok {
        app.server.busy = true;
        app.server.login_error.clear();
        let (u, p) = (app.server.login_user.clone(), app.server.login_password.clone());
        app.io.login(&app.server.settings, &u, &p);
        return true;
    }
    false
}

fn server_tab(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let accounts = app.server.settings.accounts;
    // Server cũ không bật tài khoản mà có token: nhập token.
    if !accounts && app.server.info.as_ref().is_some_and(|i| i.auth_required) {
        ui.horizontal(|ui| {
            ui.label("Token");
            ui.add(egui::TextEdit::singleline(&mut app.server.settings.token).password(true).desired_width(f32::INFINITY));
        });
    }
    if app.server.offline {
        crate::start::offline_banner(app, ui);
    }
    if app.server.local_project.is_some() {
        local_project_ui(app, ui);
        return;
    }
    if accounts || app.server.info.is_none() {
        if app.server.me.is_none() {
            ui.horizontal(|ui| {
                ui.weak(tr("Chưa đăng nhập."));
                if ui.button(format!("\u{E428} {}", tr("Đăng nhập"))).on_hover_text(tr("Đăng nhập để lưu dự án")).clicked() {
                    app.server.login_dismissed = false;
                    if app.server.info.is_none() {
                        app.connect_server();
                    }
                }
            });
            confirm_delete_ui(app, ui);
            return;
        }
    }

    if accounts {
        if !account_ui(app, ui) {
            return;
        }
    }

    let upload_enabled = (app.server.offline || app.server.info.as_ref().is_some_and(|i| i.upload_enabled)) && app.server.can_edit();
    if accounts && app.store.enabled() && app.server.in_project {
        offline_store_ui(app, ui);
    }
    if app.server.info.is_some() || app.server.offline {
        ui.add_space(4.0);
        let text = if accounts { tr("📥 Import file IFC vào dự án…") } else { tr("📥 Import file IFC lên server…") };
        let b = egui::Button::new(egui::RichText::new(text).size(15.0)).min_size(egui::vec2(ui.available_width(), 30.0));
        let r = ui.add_enabled(upload_enabled, b);
        let r = if upload_enabled {
            r.on_hover_text(tr("Chọn một hoặc nhiều file .ifc trên máy: tải lên server và mở luôn trong khung xem"))
        } else if app.server.can_edit() {
            r.on_disabled_hover_text(tr("Server không bật upload (IFC_ENABLE_UPLOAD=false)"))
        } else {
            r.on_disabled_hover_text(tr("Bạn chỉ có quyền Xem trong dự án này"))
        };
        if r.clicked() {
            app.io.pick_ifc(Pick::Upload(None));
        }
        ui.add_space(4.0);
        let n = app.server.files.len();
        ui.horizontal_wrapped(|ui| {
            if n == 0 && !app.server.busy {
                ui.weak(if upload_enabled { tr("Chưa có file nào. Bấm Import để đưa mô hình lên server.") } else { tr("Chưa có file nào.") });
            } else {
                ui.weak(trf!("{n} file của dự án nằm trong tab"; n = n));
                if ui.link("\u{E24A} Directory").clicked() {
                    app.left_tab = LeftTab::Directory;
                }
                ui.weak(tr("(bấm 👁 để nạp)."));
            }
        });
    }
    confirm_delete_ui(app, ui);
}

/// Dự án trong máy đang mở (bản desktop): tên, thêm file.
fn local_project_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let Some(p) = app.server.local_project.clone() else { return };
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(format!("\u{E560} {}", p.name)).strong());
        if ui.small_button(crate::icons::rich("✏")).on_hover_text(tr("Đổi tên dự án")).clicked() {
            app.server.rename_project = Some((p.id, p.name.clone(), true));
        }
    });
    ui.weak(tr("Dự án chỉ có trong máy này: file được chép vào kho của app, không lên server."));
    ui.add_space(6.0);
    let b = egui::Button::new(crate::icons::rich(tr("📥 Thêm file IFC vào dự án…"))).min_size(egui::vec2(ui.available_width(), 30.0));
    if ui.add(b).on_hover_text(tr("Chọn một hoặc nhiều file .ifc (hoặc kéo thả vào cửa sổ)")).clicked() {
        app.io.pick_ifc(Pick::Add(None));
    }
    ui.add_space(4.0);
    let n = app.dir.files.len();
    ui.horizontal_wrapped(|ui| {
        ui.weak(trf!("{n} file của dự án nằm trong tab"; n = n));
        if ui.link("\u{E24A} Directory").clicked() {
            app.left_tab = LeftTab::Directory;
        }
    });
    if app.store.enabled() {
        ui.add_space(6.0);
        ui.weak(trf!("Thư mục dữ liệu: {}", app.store.root().map(|r| r.display().to_string()).unwrap_or_default()));
    }
    confirm_delete_ui(app, ui);
}

/// Bản trong máy của dự án đang mở (bản desktop): ghim offline, dung lượng, xoá.
fn offline_store_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let base = app.server.settings.base_url.clone();
    let project = app.server.settings.project;
    let (n, bytes) = app.store.project_usage(&base, Some(project));
    let mut pinned = app.store.pinned(&base, project);
    ui.add_space(4.0);
    egui::CollapsingHeader::new(tr("💾 Bản trong máy (offline)")).default_open(app.server.offline || pinned).show(ui, |ui| {
        let r = ui.checkbox(&mut pinned, tr("Luôn giữ bản mới nhất của mọi file trong máy"));
        if r.on_hover_text(tr("Tải về máy mọi file của dự án và cập nhật mỗi khi có bản mới trên server, để mở được khi không có mạng")).changed() {
            app.set_pinned(pinned);
        }
        ui.weak(trf!("{n} file, {mb} MB trong máy"; n = n, mb = format!("{:.1}", bytes as f64 / 1e6)));
        ui.weak(tr("File đã mở một lần cũng được giữ lại trong máy."));
        let queued = app.outbox_len();
        if queued > 0 {
            ui.colored_label(egui::Color32::from_rgb(190, 120, 0), trf!("{n} thay đổi (ghi chú, view, thư mục) chờ gửi lên server khi có mạng"; n = queued));
        }
        if n > 0 && ui.add_enabled(!app.server.offline, egui::Button::new(crate::icons::rich(tr("🗑 Xoá bản trong máy")))).clicked() {
            app.clear_project_store();
        }
        if let Some(root) = app.store.root() {
            ui.weak(trf!("Thư mục dữ liệu: {p}"; p = root.display()));
        }
    });
}

/// Chọn dự án, thành viên dự án. Trả về false khi chưa đăng nhập (không hiện danh sách file).
fn account_ui(app: &mut ViewerApp, ui: &mut egui::Ui) -> bool {
    use api_types::{ProjectKind, Role};
    // Đăng nhập, tài khoản, nhóm: ở trang danh sách dự án (nút trên cùng), không lặp lại ở đây.
    let Some(me) = app.server.me.clone() else { return false };
    if let Some(sc) = &me.share {
        ui.strong(format!("\u{E256} {}", sc.project_name));
        ui.weak(trf!("Bạn đang xem qua link chia sẻ (chỉ đọc), hết hạn {}", crate::shared::format_time(sc.expires)));
        return true;
    }

    // Danh sách dự án, nhóm theo chủ sở hữu.
    let current = app.server.settings.project;
    let mut groups: Vec<(String, Vec<&api_types::ProjectInfo>)> = Vec::new();
    for p in &app.server.projects {
        let group = match p.kind {
            ProjectKind::Personal if p.owner == me.user.display_name && p.role == Role::Manager => tr("Của tôi").to_owned(),
            ProjectKind::Personal | ProjectKind::Common => trf!("Của {}", p.owner),
            ProjectKind::Team => trf!("Nhóm {}", p.owner),
        };
        match groups.iter_mut().find(|g| g.0 == group) {
            Some(g) => g.1.push(p),
            None => groups.push((group, vec![p])),
        }
    }
    let mut pick = None;
    let mut delete = None;
    ui.horizontal(|ui| {
        ui.strong(tr("📁 Dự án"));
        let selected = app.server.project_name();
        egui::ComboBox::from_id_salt("project").width(ui.available_width() - 8.0).selected_text(selected).show_ui(ui, |ui| {
            for (g, list) in &groups {
                ui.weak(g);
                for p in list {
                    let label = format!("   {}  ·  {}", p.name, crate::i18n::role(p.role));
                    if ui.selectable_label(p.id == current, label).clicked() {
                        pick = Some(p.id);
                    }
                }
            }
        });
    });
    let mut members = false;
    if let Some(p) = app.server.projects.iter().find(|p| p.id == current) {
        ui.horizontal_wrapped(|ui| {
            ui.weak(trf!("Quyền của bạn: {}", crate::i18n::role(p.role)));
            if p.role == Role::Manager {
                if ui.small_button(crate::icons::rich(tr("✏ Đổi tên…"))).clicked() {
                    app.server.rename_project = Some((p.id, p.name.clone(), false));
                }
                if ui.small_button(crate::icons::rich(tr("🗑 Xoá dự án…"))).clicked() {
                    delete = Some((p.id, p.name.clone()));
                }
            }
        });
    }
    // Thành viên của dự án đang mở (mọi thành viên xem được; Sửa thêm người; Quản lý đổi quyền, bỏ người).
    if let Some(my) = app.server.projects.iter().find(|p| p.id == current).map(|p| p.role) {
        // Offline: không tải danh sách thành viên (tải khi có mạng lại).
        if app.server.offline && app.server.members.loaded_for == current && app.server.members.members.is_empty() {
            app.server.members.loaded_for = 0;
        }
        if app.server.members.loaded_for != current && !app.server.offline {
            app.server.members.loaded_for = current;
            app.server.members.project = current;
            app.server.members.members.clear();
            app.io.project_members(&app.server.settings, current);
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong(tr("👥 Thành viên dự án"));
            if my >= Role::Editor {
                let (text, tip) = if my == Role::Manager {
                    (tr("✏ Sửa…"), tr("Thêm người / nhóm, đổi quyền, bỏ khỏi dự án"))
                } else {
                    (tr("➕ Thêm người…"), tr("Thêm người hoặc nhóm vào dự án (quyền Xem hoặc Sửa)"))
                };
                if ui.small_button(text).on_hover_text(tip).clicked() {
                    members = true;
                }
            }
        });
        let list = &app.server.members.members;
        if list.is_empty() {
            ui.weak(if app.server.offline { tr("Cần kết nối server để xem thành viên.") } else { tr("Đang tải…") });
        }
        egui::Grid::new("project-members-inline").num_columns(2).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
            for m in list {
                let icon = if m.team_id.is_some() { "\u{E4D6}" } else { "\u{E4C2}" };
                let mine = m.user_id == Some(me.user.id);
                let name = if mine { trf!("{icon} {} (bạn)", m.name; icon = icon) } else { format!("{icon} {}", m.name) };
                ui.label(name);
                ui.weak(if m.fixed { tr("Quản lý (chủ)") } else { crate::i18n::role(m.role) });
                ui.end_row();
            }
        });
    }
    crate::site::shares_ui(app, ui);
    crate::photos::dashboard_settings_ui(app, ui);
    if members {
        app.open_members();
    }
    if let Some(id) = pick {
        app.select_project(id);
    }
    if let Some((id, name)) = delete {
        app.server.confirm_delete = Some(crate::app::ConfirmDelete::Project(id, name));
    }

    true
}

fn confirm_delete_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    confirm_delete_window(app, &ui.ctx().clone());
}

pub(crate) fn confirm_delete_window(app: &mut ViewerApp, ctx: &egui::Context) {
    use crate::app::ConfirmDelete;
    let Some(c) = app.server.confirm_delete.clone() else { return };
    let text = match &c {
        ConfirmDelete::File(p, _) => trf!("Xoá file \"{p}\" khỏi dự án trên server? Mọi thành viên dự án sẽ không thấy file này nữa; không lấy lại được từ viewer."; p = p),
        ConfirmDelete::Project(_, n) => {
            trf!("Xoá dự án \"{n}\"? Dự án biến mất khỏi danh sách của mọi người; thư mục file được chuyển vào _projects/_deleted trên server (admin lấy lại được)."; n = n)
        }
    };
    let mut close = false;
    egui::Window::new(tr("Xác nhận xoá")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(ctx, |ui| {
        ui.set_max_width(320.0);
        ui.label(text);
        ui.horizontal(|ui| {
            if ui.button(crate::icons::rich(tr("🗑 Xoá"))).clicked() {
                match &c {
                    ConfirmDelete::File(p, id) => {
                        app.io.delete_file(&app.server.settings, p);
                        if let Some(id) = id {
                            app.dir_actions.push(crate::directory::DirAction::Discard(vec![*id]));
                        }
                    }
                    ConfirmDelete::Project(id, _) => app.io.delete_project(&app.server.settings, *id),
                }
                close = true;
            }
            if ui.button(tr("Huỷ")).clicked() {
                close = true;
            }
        });
    });
    if close {
        app.server.confirm_delete = None;
    }
}

// ---------------------------------------------------------------------------
// Bảng phải: mặt cắt, thuộc tính, plugin
// ---------------------------------------------------------------------------

pub fn right_panel(app: &mut ViewerApp, root: &mut egui::Ui) {
    egui::Panel::right("right-panel").default_size(340.0).min_size(260.0).resizable(true).frame(crate::theme::side_frame()).show(root, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let open = std::mem::take(&mut app.open_section_panel).then_some(true);
            egui::CollapsingHeader::new(tr("✂ Mặt cắt")).default_open(false).open(open).show(ui, |ui| section_ui(app, ui));
            if !app.measure.items.is_empty() {
                let n = app.measure.items.len();
                egui::CollapsingHeader::new(trf!("📏 Phép đo ({n})"; n = n)).default_open(true).show(ui, |ui| measure_list(app, ui));
            }
            ui.separator();
            properties_ui(app, ui);
            ui.separator();
            plugin_ui(app, ui);
        });
    });
}

fn section_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let Some(scene) = &app.scene else {
        ui.weak(tr("Chưa mở mô hình."));
        return;
    };
    let b = scene.geometry.bounds;
    let mut kind = match app.section {
        SectionMode::Off => 0,
        SectionMode::Plane { .. } | SectionMode::Free { .. } => 1,
        SectionMode::Box { .. } => 2,
    };
    let cut = egui::Button::selectable(app.cut_tool, tr("✂ Kéo cắt: bấm lên bề mặt để đặt mặt cắt"));
    if ui.add(cut).clicked() {
        app.cut_tool = !app.cut_tool;
        app.measure.tool = None;
    }
    ui.horizontal(|ui| {
        ui.radio_value(&mut kind, 0, tr("Tắt"));
        ui.radio_value(&mut kind, 1, tr("Mặt phẳng"));
        ui.radio_value(&mut kind, 2, tr("Hộp"));
    });
    app.section = match (kind, app.section) {
        (0, _) => SectionMode::Off,
        (1, s @ (SectionMode::Plane { .. } | SectionMode::Free { .. })) | (2, s @ SectionMode::Box { .. }) => s,
        (1, _) => SectionMode::Plane { axis: Axis::Z, offset: b.center()[2], flip: false },
        _ => SectionMode::default_box(&b),
    };
    let pad = 0.01;
    if app.section != SectionMode::Off {
        ui.weak(tr("Mẹo: kéo tay nắm tròn trong khung 3D để dịch mặt cắt."));
    }
    let mut align = None;
    match &mut app.section {
        SectionMode::Off => {}
        SectionMode::Free { point, normal } => {
            let n = glam::Vec3::from(*normal);
            ui.label(trf!("Mặt cắt tự do, pháp tuyến ({:.2}, {:.2}, {:.2})", n.x, n.y, n.z));
            ui.horizontal(|ui| {
                if ui.button(tr("Đảo chiều")).clicked() {
                    *normal = (-n).to_array();
                }
                if ui.button(tr("Căn theo trục gần nhất")).clicked() {
                    let axis = crate::gizmo::nearest_axis(n);
                    let i = axis.index();
                    align = Some(SectionMode::Plane { axis, offset: point[i], flip: n[i] < 0.0 });
                }
            });
        }
        SectionMode::Plane { axis, offset, flip } => {
            egui::ComboBox::from_label(tr("Trục"))
                .selected_text(axis.label())
                .show_ui(ui, |ui| {
                    for a in [Axis::X, Axis::Y, Axis::Z] {
                        ui.selectable_value(axis, a, a.label());
                    }
                });
            let i = axis.index();
            *offset = offset.clamp(b.min[i] - pad, b.max[i] + pad);
            ui.add(egui::Slider::new(offset, (b.min[i] - pad)..=(b.max[i] + pad)).text(tr("vị trí (m)")));
            ui.checkbox(flip, tr("Đảo chiều"));
            if *axis == Axis::Z && !scene.model.storeys.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(tr("Cắt tại tầng:"));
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
                ui.label(trf!("Trục {name}"; name = name));
                let range = (b.min[i] - pad)..=(b.max[i] + pad);
                ui.add(egui::Slider::new(&mut min[i], range.clone()).text(tr("từ")));
                ui.add(egui::Slider::new(&mut max[i], range).text(tr("đến")));
                if min[i] > max[i] {
                    std::mem::swap(&mut min[i], &mut max[i]);
                }
            }
            if ui.button(tr("Đặt lại hộp")).clicked() {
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
    ui.heading(tr("Thuộc tính"));
    let Some(scene) = &app.scene else {
        ui.weak(tr("Chưa mở mô hình."));
        return;
    };
    let files: Vec<&crate::directory::ModelFile> = app.dir.selected_files.iter().filter_map(|id| app.dir.file(*id)).collect();
    if let ([f], [r]) = (files.as_slice(), scene.selected_ranges.as_slice()) {
        ui.label(RichText::new(format!("\u{E23A} {}", f.display())).strong());
        egui::Grid::new("file-attrs").num_columns(2).striped(true).show(ui, |ui| {
            let mut row = |k: &str, v: String| {
                ui.label(RichText::new(k).weak());
                ui.add(egui::Label::new(v).wrap());
                ui.end_row();
            };
            row(tr("Tên file"), f.name.clone());
            row(tr("Dung lượng"), format!("{:.1} MB", f.size as f64 / 1e6));
            row(tr("Phần tử"), format!("{}", r.end - r.start));
            row(tr("Tam giác"), format!("{}", f.triangles));
            if let Some(p) = &f.remote {
                row(tr("Trên server"), crate::io::split_remote(p).1.to_owned());
            }
        });
        ui.add_space(4.0);
        ui.weak(tr("Đã chọn toàn bộ cấu kiện của file. H: ẩn · I: cô lập · F: phóng tới · Esc: bỏ chọn"));
        let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
        for e in r.clone() {
            let el = scene.model.element(e);
            if el.has_geometry {
                *counts.entry(el.ifc_type.as_str()).or_insert(0) += 1;
            }
        }
        ui.collapsing(trf!("Loại đối tượng ({})", counts.len()), |ui| {
            for (t, n) in counts {
                ui.label(format!("{t}: {n}"));
            }
        });
        return;
    }
    if scene.multi_selection() {
        // Chọn nhiều (Ctrl + bấm, quét vùng, nhiều file): tóm tắt.
        let list = scene.selection_elements();
        let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
        for &e in &list {
            let el = scene.model.element(e);
            if el.has_geometry {
                *counts.entry(el.ifc_type.as_str()).or_insert(0) += 1;
            }
        }
        let n: u32 = counts.values().sum();
        ui.label(RichText::new(trf!("{n} cấu kiện đang chọn"; n = n)).strong());
        for f in &files {
            ui.label(format!("\u{E23A} {}", f.display()));
        }
        ui.weak(tr("H: ẩn · I: chỉ hiện · F: phóng tới · Esc: bỏ chọn · chuột phải lên phần đang chọn để thêm thao tác"));
        ui.add_space(4.0);
        egui::Grid::new("multi-types").num_columns(2).striped(true).show(ui, |ui| {
            for (t, k) in counts {
                ui.label(t);
                ui.label(k.to_string());
                ui.end_row();
            }
        });
        // Từng mục đang chọn (cấu kiện hoặc assembly), mở ra để xem thuộc tính.
        let roots = scene.selection_roots();
        let mut go_storey = None;
        if !roots.is_empty() {
            ui.separator();
            let open = roots.len() <= 3;
            for &e in roots.iter().take(500) {
                let el = scene.model.element(e);
                let title = format!("{} · {}", el.label(), el.ifc_type);
                egui::CollapsingHeader::new(title).id_salt(("multi-item", e)).default_open(open).show(ui, |ui| {
                    if let Some(s) = element_details(ui, scene, &app.dir, e, false) {
                        go_storey = Some(s);
                    }
                });
            }
            if roots.len() > 500 {
                ui.weak(trf!("… và {n} mục khác"; n = roots.len() - 500));
            }
        }
        if let Some(s) = go_storey {
            app.set_selection(Some(s));
            app.reveal = Some(s);
        }
        return;
    }
    let Some(sel) = scene.selected else {
        ui.weak(tr("Bấm vào một đối tượng trong khung 3D hoặc trong cây để xem thuộc tính.\nGiữ Ctrl + bấm hoặc kéo chuột trái quét vùng để chọn nhiều."));
        return;
    };
    let go_storey = element_details(ui, scene, &app.dir, sel, true);
    if let Some(s) = go_storey {
        app.set_selection(Some(s));
        app.reveal = Some(s);
    }
}

/// Thuộc tính của một phần tử (thuộc tính cơ bản, tầng, Pset / Qto). Trả về tầng được bấm.
fn element_details(
    ui: &mut egui::Ui,
    scene: &crate::scene::Scene,
    dir: &crate::directory::Directory,
    sel: ifc_core::ElementIndex,
    open_psets: bool,
) -> Option<ifc_core::ElementIndex> {
    let m = &scene.model;
    let el = m.element(sel);
    let mut go_storey = None;
    egui::Grid::new(("attrs", sel)).num_columns(2).striped(true).show(ui, |ui| {
        let mut row = |k: &str, v: String| {
            ui.label(RichText::new(k).weak());
            ui.add(egui::Label::new(v).wrap());
            ui.end_row();
        };
        if dir.files.len() > 1 {
            if let Some(f) = dir.file_of(sel) {
                row("File", f.display().to_owned());
            }
        }
        row(tr("Tên"), el.name.clone().unwrap_or_else(|| "—".into()));
        row(tr("Loại IFC"), el.ifc_type.clone());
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
            row(tr("Cao độ"), format!("{z}"));
        }
        if let Some(d) = &el.description {
            row(tr("Mô tả"), d.clone());
        }
        let b = scene.bounds_of(sel);
        if b.is_valid() {
            let s = b.size();
            row(tr("Kích thước hộp bao"), format!("{:.3} × {:.3} × {:.3} m", s[0], s[1], s[2]));
        }
    });
    if let Some(s) = el.storey {
        ui.horizontal(|ui| {
            ui.weak(tr("Tầng:"));
            if ui.link(m.element(s).label()).clicked() {
                go_storey = Some(s);
            }
        });
    }

    for pset in m.property_sets_of(sel) {
        let icon = match pset.kind {
            PropertySetKind::Properties => "\u{E198}",
            PropertySetKind::Quantities => "\u{E7BC}",
        };
        let title = if pset.from_type { format!("{icon} {} (Type)", pset.name) } else { format!("{icon} {}", pset.name) };
        egui::CollapsingHeader::new(title).id_salt(("pset", sel, pset.express_id, pset.from_type)).default_open(open_psets).show(ui, |ui| {
            egui::Grid::new(("pset-grid", sel, pset.express_id, pset.from_type)).num_columns(2).striped(true).show(ui, |ui| {
                for p in &pset.properties {
                    ui.label(RichText::new(crate::i18n::tr_dyn(&p.name)).weak());
                    let v = match &p.unit {
                        Some(u) => format!("{} {u}", p.value),
                        // "Có" / "Không" của giá trị đúng-sai cũng được dịch.
                        None => crate::i18n::tr_dyn(&p.value.to_string()),
                    };
                    ui.add(egui::Label::new(v).wrap());
                    ui.end_row();
                }
            });
        });
    }
    go_storey
}

// ---------------------------------------------------------------------------
// Đo, X-ray, ghi chú
// ---------------------------------------------------------------------------

fn measure_menu(app: &mut ViewerApp, ui: &mut egui::Ui, has_scene: bool) {
    let active = app.measure.tool.is_some();
    ui.add_enabled_ui(has_scene, |ui| {
        let text = if active { RichText::new(tr("📏 Đo ▾")).strong().color(Color32::from_rgb(230, 110, 20)) } else { RichText::new(tr("📏 Đo ▾")) };
        ui.menu_button(text, |ui| {
            for t in crate::measure::Tool::ALL {
                if ui.add(egui::Button::selectable(app.measure.tool == Some(t), t.label())).clicked() {
                    app.measure.start(t);
                    app.cut_tool = false;
                    ui.close();
                }
            }
            ui.separator();
            ui.weak(tr("Bắt điểm: □ đỉnh · △ trung điểm · ✕ cạnh · ○ mặt"));
            if active && ui.button(tr("Thoát công cụ đo (Esc)")).clicked() {
                app.measure.tool = None;
                ui.close();
            }
            if ui.add_enabled(!app.measure.items.is_empty(), egui::Button::new(crate::icons::rich(tr("🗑 Xoá tất cả phép đo")))).clicked() {
                app.measure.clear();
                ui.close();
            }
        })
        .response
        .on_hover_text(tr("Đo khoảng cách, khoảng cách tới mặt / cạnh, cao độ điểm"));
    });
}

fn measure_list(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let z0 = app.scene.as_ref().map_or(0.0, |s| s.geometry.origin[2]);
    let mut remove = None;
    for (i, it) in app.measure.items.iter().enumerate() {
        ui.horizontal_top(|ui| {
            if ui.small_button("\u{E4F8}").on_hover_text(tr("Xoá phép đo")).clicked() {
                remove = Some(i);
            }
            ui.add(egui::Label::new(it.describe(z0)).wrap());
        });
    }
    if let Some(i) = remove {
        app.measure.items.remove(i);
    }
    if ui.small_button(crate::icons::rich(tr("🗑 Xoá tất cả"))).clicked() {
        app.measure.clear();
    }
}

fn notes_tab(app: &mut ViewerApp, ui: &mut egui::Ui) {
    if app.scene.is_none() {
        ui.weak(tr("Chưa mở mô hình."));
        return;
    }
    ui.checkbox(&mut app.notes.visible, tr("Hiện ghi chú trong khung nhìn"));
    ui.weak(tr("Thêm ghi chú: chuột phải lên cấu kiện → 📝 Thêm ghi chú. Kéo nhãn để dời, bấm đúp để sửa."));
    ui.separator();
    if app.shared.active() {
        ui.weak(tr("👥 Ghi chú dùng chung với mọi thành viên dự án (tự tải lại mỗi 30 giây)."));
    }
    let key = app.dir.key();
    let list = app.notes.list(&key).to_vec();
    // Trao đổi với Tekla, Revit, Navisworks, BIMcollab… theo chuẩn BCF 2.1.
    ui.horizontal(|ui| {
        if ui.button(crate::icons::rich(tr("📥 Nhập BCF…"))).on_hover_text(tr("Nhập ghi chú (topic) từ file .bcf / .bcfzip")).clicked() {
            app.pick_bcf();
        }
        if ui.add_enabled(!list.is_empty(), egui::Button::new(crate::icons::rich(tr("📤 Xuất BCF")))).on_hover_text(tr("Xuất các ghi chú ra file .bcf (BCF 2.1) để mở trong phần mềm khác")).clicked() {
            app.export_bcf();
        }
    });
    if list.is_empty() {
        ui.weak(tr("Chưa có ghi chú nào cho tập file này."));
        return;
    }
    let open = list.iter().filter(|n| !n.is_done()).count();
    let mut remove_all = false;
    ui.horizontal(|ui| {
        ui.label(trf!("{open} đang mở · {} đã xử lý", list.len() - open; open = open));
        // Xoá tất cả: bấm lần đầu hỏi lại, bấm "Xoá" lần nữa mới xoá.
        let confirm_id = ui.make_persistent_id("notes-remove-all");
        let confirming = ui.data(|d| d.get_temp::<bool>(confirm_id)).unwrap_or(false);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if confirming {
                if ui.small_button(tr("Huỷ")).clicked() {
                    ui.data_mut(|d| d.remove::<bool>(confirm_id));
                }
                let n = list.len();
                if ui.add(egui::Button::new(RichText::new(trf!("Xoá {n} ghi chú"; n = n)).color(Color32::WHITE)).small().fill(Color32::from_rgb(200, 60, 50))).clicked() {
                    remove_all = true;
                    ui.data_mut(|d| d.remove::<bool>(confirm_id));
                }
            } else if ui.small_button(crate::icons::rich(tr("🗑 Xoá tất cả"))).on_hover_text(tr("Xoá mọi ghi chú của tập file này")).clicked() {
                ui.data_mut(|d| d.insert_temp(confirm_id, true));
            }
        });
    });
    if remove_all {
        let mut skipped = 0;
        for n in &list {
            if app.can_edit_shared(n.author_id) {
                app.delete_note(n.id);
            } else {
                skipped += 1;
            }
        }
        if skipped > 0 {
            app.notify(trf!("Bỏ qua {n} ghi chú của người khác (chỉ người tạo hoặc người Sửa mới xoá được)"; n = skipped), true);
        }
        return;
    }
    let mut remove = None;
    let mut focus = None;
    let mut toggle = None;
    let mut reply: Option<(i64, String)> = None;
    let shared = app.shared.active();
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        for n in &list {
            let can_edit = app.can_edit_shared(n.author_id);
            let fill = if n.is_done() { egui::Color32::from_rgba_unmultiplied(120, 200, 120, 30) } else { egui::Color32::TRANSPARENT };
            egui::Frame::group(ui.style()).fill(fill).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if let Some(a) = &n.author {
                    ui.label(RichText::new(format!("\u{E4C2} {a} · {}", crate::shared::format_time(n.created))).small());
                }
                if let Some(l) = &n.element_label {
                    ui.label(RichText::new(l).small().weak());
                }
                ui.label(&n.text);
                for r in &n.replies {
                    ui.indent(("reply", n.id, r.time), |ui| {
                        ui.label(RichText::new(format!("↳ {} · {}", r.author, crate::shared::format_time(r.time))).small().weak());
                        ui.label(&r.text);
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button(crate::icons::rich(tr("🎯 Tới"))).on_hover_text(tr("Quay camera về ghi chú")).clicked() {
                        focus = Some(n.anchor);
                    }
                    let (label, tip) = if n.is_done() { (tr("↺ Mở lại"), tr("Đánh dấu chưa xử lý")) } else { (tr("✔ Đã xử lý"), tr("Đánh dấu đã xử lý")) };
                    if ui.small_button(label).on_hover_text(tip).clicked() {
                        toggle = Some(n.id);
                    }
                    if ui.add_enabled(can_edit, egui::Button::new(crate::icons::rich(tr("✏ Sửa"))).small()).on_disabled_hover_text(tr("Chỉ người tạo hoặc người Sửa")).clicked() {
                        app.note_editor.edit(n);
                    }
                    if ui.add_enabled(can_edit, egui::Button::new(crate::icons::rich(tr("🗑 Xoá"))).small()).on_disabled_hover_text(tr("Chỉ người tạo hoặc người Sửa")).clicked() {
                        remove = Some(n.id);
                    }
                });
                if let (true, Some(sid)) = (shared, n.server_id) {
                    ui.horizontal(|ui| {
                        let draft = &mut app.reply_draft;
                        if draft.0 != n.id {
                            let mut empty = String::new();
                            let r = ui.add(egui::TextEdit::singleline(&mut empty).hint_text(tr("Trả lời…")).desired_width(ui.available_width() - 40.0));
                            if r.gained_focus() || !empty.is_empty() {
                                *draft = (n.id, empty);
                            }
                        } else {
                            let r = ui.add(egui::TextEdit::singleline(&mut draft.1).hint_text(tr("Trả lời…")).desired_width(ui.available_width() - 40.0));
                            let send = (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.small_button("➤").clicked();
                            if send && !draft.1.trim().is_empty() {
                                reply = Some((sid, std::mem::take(&mut draft.1)));
                            }
                        }
                    });
                }
            });
        }
    });
    if let Some(id) = remove {
        app.delete_note(id);
    }
    if let Some(id) = toggle {
        if let Some(n) = app.notes.by_file.values_mut().flatten().find(|n| n.id == id) {
            n.status = if n.is_done() { crate::notes::STATUS_OPEN.into() } else { crate::notes::STATUS_DONE.into() };
        }
        app.push_note(id);
    }
    if let Some((sid, text)) = reply {
        app.push_note_reply(sid, text);
    }
    if let Some(a) = focus {
        app.camera.target = glam::Vec3::from(a);
        app.notes.visible = true;
    }
}

/// Nút hình lập phương chuyển giữa phối cảnh và chiếu song song (orthographic).
fn projection_toggle(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let ortho = app.prefs.ortho;
    let label = if ortho { tr("Song song") } else { tr("Phối cảnh") };
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, ui.visuals().text_color());
    let pad = ui.spacing().button_padding;
    let icon = egui::vec2(20.0, 16.0);
    let size = egui::vec2(pad.x * 2.0 + icon.x + 6.0 + galley.size().x, ui.spacing().interact_size.y.max(icon.y + pad.y * 2.0));
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hint = if ortho { tr("Đang chiếu song song (orthographic) · bấm để chuyển sang phối cảnh") } else { tr("Đang xem phối cảnh (perspective) · bấm để chuyển sang chiếu song song") };
    let resp = resp.on_hover_text(hint);
    if ui.is_rect_visible(rect) {
        let v = ui.style().interact_selectable(&resp, ortho);
        ui.painter().rect(rect, v.corner_radius, v.weak_bg_fill, v.bg_stroke, egui::StrokeKind::Inside);
        let c = Color32::from_rgb(40, 110, 205);
        let stroke = egui::Stroke::new(1.4, c);
        let r = egui::Rect::from_min_size(egui::pos2(rect.left() + pad.x, rect.center().y - icon.y / 2.0), icon);
        // Mặt trước và mặt sau của khối lập phương: song song thì hai mặt bằng nhau,
        // phối cảnh thì mặt sau nhỏ lại (các cạnh hội tụ).
        let front = egui::Rect::from_min_size(egui::pos2(r.left(), r.top() + 5.0), egui::vec2(11.0, 11.0));
        let back = if ortho {
            front.translate(egui::vec2(6.0, -5.0))
        } else {
            egui::Rect::from_center_size(front.center() + egui::vec2(7.0, -5.0), egui::vec2(6.5, 6.5))
        };
        let p = ui.painter();
        p.rect_filled(front, 1.0, c.gamma_multiply(0.18));
        p.rect_stroke(back, 0.0, egui::Stroke::new(1.0, c.gamma_multiply(0.6)), egui::StrokeKind::Middle);
        for (a, b) in [
            (front.left_top(), back.left_top()),
            (front.right_top(), back.right_top()),
            (front.right_bottom(), back.right_bottom()),
            (front.left_bottom(), back.left_bottom()),
        ] {
            p.line_segment([a, b], egui::Stroke::new(1.0, c.gamma_multiply(0.6)));
        }
        p.rect_stroke(front, 1.0, stroke, egui::StrokeKind::Middle);
        p.galley(egui::pos2(r.right() + 6.0, rect.center().y - galley.size().y / 2.0), galley, v.text_color());
    }
    if resp.clicked() {
        app.prefs.ortho = !ortho;
    }
}

/// Thư mục gốc của tab Directory: tên dự án đang mở (trên server hoặc trong máy), không ở dự án
/// thì tên file IFC đầu tiên. Người Quản lý (hoặc chủ dự án trong máy) đổi tên được.
fn directory_root(app: &ViewerApp) -> crate::directory::Root {
    let s = &app.server;
    let (project, rename) = if let Some(p) = &s.local_project {
        (Some(p.name.clone()), Some((p.id, p.name.clone(), true)))
    } else if s.settings.accounts && s.in_project {
        let p = s.projects.iter().find(|p| p.id == s.settings.project);
        let rename = p.filter(|p| p.role == api_types::Role::Manager && !s.is_guest() && !s.offline).map(|p| (p.id, p.name.clone(), false));
        (p.map(|p| p.name.clone()), rename)
    } else {
        (None, None)
    };
    crate::directory::Root { name: crate::directory::Root::name_for(project, &app.dir), rename }
}
