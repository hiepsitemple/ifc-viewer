//! Menu chuột phải trong khung nhìn và các lệnh trên cấu kiện.

use super::*;

impl ViewerApp {
    /// Nội dung menu chuột phải. Trả về lệnh được chọn.
    pub(super) fn context_menu(&mut self, ui: &mut egui::Ui) -> Option<Cmd> {
        let mut cmd = None;
        let Some(scene) = &self.scene else {
            ui.weak(tr("Chưa mở mô hình."));
            return None;
        };
        let target = self.context.unwrap_or(ContextTarget { element: None, point: Vec3::ZERO, normal: Vec3::Z, picked: false });
        let mut color_cmd = None;
        let has_colors = !scene.element_colors.is_empty() || !self.type_colors.is_empty();
        let can_mark = self.can_mark_site();
        let mut site_cmd = None;
        ui.set_min_width(270.0);
        let mut item = |ui: &mut egui::Ui, text: &str, c: Cmd| {
            if ui.button(crate::icons::rich(text)).clicked() {
                cmd = Some(c);
                ui.close();
            }
        };
        // Chọn nhiều: chỉ có lệnh cho cả lựa chọn (không có lệnh cho riêng một phần tử).
        let multi = target.element.filter(|e| scene.multi_selection() && scene.is_selected(*e));
        if let Some(e) = multi {
            let sel = scene.selection_elements();
            // Đếm như bảng thuộc tính: chỉ cấu kiện có hình (không tính cụm / tầng).
            let n = sel.iter().filter(|&&e| scene.model.element(e).has_geometry).count();
            ui.label(egui::RichText::new(trf!("{n} cấu kiện đang chọn"; n = n)).strong());
            item(ui, tr("🎯 Chỉ hiện các phần tử đang chọn"), Cmd::IsolateSelection);
            item(ui, tr("🙈 Ẩn các phần tử đang chọn"), Cmd::HideSelection);
            item(ui, tr("🔍 Phóng tới lựa chọn"), Cmd::FitSelection);
            item(ui, tr("👻 Làm trong suốt các phần tử đang chọn"), Cmd::GhostSelection);
            item(ui, tr("📊 Xuất Excel các phần tử đang chọn…"), Cmd::ExportSelection);
            item(ui, tr("📝 Thêm ghi chú cho các phần tử đang chọn…"), Cmd::AddNoteSelection(e, target.point));
            if can_mark {
                let roots = self.selection_roots();
                ui.menu_button(crate::icons::rich(tr("🏗 Trạng thái lắp dựng")), |ui| {
                    erection_menu(ui, &self.site.date, self.site.colors, roots, &mut site_cmd);
                });
            }
            ui.separator();
            let first = sel.first().copied().unwrap_or(e);
            let edit = color_menu(ui, tr("🎨 Màu và trong suốt"), scene.custom_color(first), scene.element_transparency.get(&first).copied());
            if let Some(c) = edit.color {
                color_cmd = Some(Cmd::ColorSelection(c));
            }
            if let Some(t) = edit.transparency {
                color_cmd = Some(Cmd::AlphaSelection(t));
            }
            ui.separator();
        }
        if let Some(e) = target.element.filter(|_| multi.is_none()) {
            let el = scene.model.element(e);
            ui.label(egui::RichText::new(el.label()).strong());
            ui.weak(&el.ifc_type);
            ui.separator();
            item(ui, tr("🎯 Chỉ hiện phần tử này"), Cmd::Isolate(e));
            item(ui, tr("🙈 Ẩn phần tử này"), Cmd::Hide(e));
            item(ui, tr("🔍 Phóng tới phần tử này"), Cmd::Fit(e));
            ui.separator();
            if target.picked {
                item(ui, tr("✂ Cắt tại mặt vừa bấm"), Cmd::Section(SectionMode::from_pick(target.point, target.normal)));
                item(
                    ui,
                    tr("✂ Cắt ngang tại cao độ này"),
                    Cmd::Section(SectionMode::Plane { axis: Axis::Z, offset: target.point.z, flip: false }),
                );
            }
            item(ui, tr("✂ Hộp cắt quanh phần tử"), Cmd::BoxAround(e));
            ui.separator();
            if ui.button(crate::icons::rich(tr("📋 Sao chép GlobalId"))).clicked() {
                ui.ctx().copy_text(el.global_id.clone());
                ui.close();
            }
            item(ui, tr("📊 Xuất Excel phần tử này…"), Cmd::ExportSelection);
            ui.separator();
            item(ui, tr("📝 Thêm ghi chú…"), Cmd::AddNote(e, target.point));
            if can_mark {
                ui.menu_button(crate::icons::rich(tr("🏗 Trạng thái lắp dựng")), |ui| {
                    erection_menu(ui, &self.site.date, self.site.colors, vec![e], &mut site_cmd);
                });
            }
            ui.separator();
            let own = scene.element_colors.get(&e).copied();
            let own_t = scene.element_transparency.get(&e).copied();
            let edit = color_menu(ui, tr("🎨 Màu và trong suốt"), own, own_t);
            if let Some(c) = edit.color {
                color_cmd = Some(Cmd::ColorElement(e, c));
            }
            if let Some(t) = edit.transparency {
                color_cmd = Some(Cmd::AlphaElement(e, t));
            }
            ui.separator();
        }
        if has_colors {
            item(ui, tr("🎨 Bỏ màu tuỳ chỉnh (phần tử, loại)"), Cmd::ClearColors);
        }
        if scene.any_ghost() {
            item(ui, tr("👻 Bỏ trong suốt tất cả"), Cmd::ClearGhost);
        }
        item(ui, tr("👁 Hiện tất cả"), Cmd::ShowAll);
        item(ui, tr("🔍 Xem toàn bộ mô hình"), Cmd::FitAll);
        if self.section != SectionMode::Off {
            item(ui, tr("✂ Tắt mặt cắt"), Cmd::SectionOff);
        }
        item(ui, tr("📷 Lưu view này"), Cmd::SaveView);
        if !scene.geometry.grid_lines.is_empty() {
            ui.separator();
            ui.menu_button(crate::icons::rich(tr("▦ Cao độ lưới trục")), |ui| {
                crate::grid::level_menu(ui, scene, &mut self.grid_levels, &mut self.prefs.show_grid);
            });
        }
        color_cmd.or(site_cmd).or(cmd)
    }

    pub(super) fn run_cmd(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Erection(list, stage) => {
                self.mark_site(&list, stage);
                return;
            }
            Cmd::FitSelection => {
                self.fit_view();
                return;
            }
            Cmd::ClearColors => {
                self.type_colors.clear();
                if let Some(scene) = &mut self.scene {
                    scene.element_colors.clear();
                }
                self.apply_type_colors();
                return;
            }
            Cmd::Fit(e) => {
                self.set_selection(Some(e));
                self.fit_view();
                return;
            }
            Cmd::FitAll => {
                self.set_selection(None);
                self.fit_view();
                return;
            }
            Cmd::ExportSelection => {
                self.export.choice.scope = Scope::Selection;
                self.show_left = true;
                self.left_tab = LeftTab::Export;
                return;
            }
            Cmd::SaveView => {
                self.left_tab = LeftTab::Views;
                self.show_left = true;
                self.view_action = Some(ViewAction::Save);
                return;
            }
            Cmd::SectionOff => {
                self.section = SectionMode::Off;
                return;
            }
            Cmd::AddNote(e, p) => {
                self.note_editor.new_for(vec![(e, p)]);
                return;
            }
            Cmd::AddNoteSelection(e, p) => {
                let Some(scene) = &self.scene else { return };
                // Một ghi chú cho mỗi mục được chọn (cấu kiện hoặc cả assembly), không phải
                // cho từng phần tử con của assembly.
                let mut targets = vec![(e, p)];
                for x in scene.selection_roots() {
                    let b = scene.bounds_of(x);
                    if x != e && b.is_valid() {
                        // Chỉ vào giữa mặt trên của hộp bao (dầm, cột: dễ thấy mũi tên).
                        let c = b.center();
                        targets.push((x, Vec3::new(c[0], c[1], b.max[2])));
                    }
                }
                self.note_editor.new_for(targets);
                return;
            }
            Cmd::ClearGhost => {
                self.type_transparency.clear();
                if let Some(scene) = &mut self.scene {
                    scene.clear_transparency();
                }
                for f in &mut self.dir.files {
                    f.transparency = None;
                }
                for f in &mut self.dir.folders {
                    f.transparency = None;
                }
                self.dir_actions.push(DirAction::ColorsChanged);
                return;
            }
            Cmd::Section(s) => {
                self.section = s;
                self.open_section_panel = true;
                return;
            }
            _ => {}
        }
        let Some(scene) = &mut self.scene else { return };
        match cmd {
            Cmd::Isolate(e) => scene.isolate(e),
            Cmd::Hide(e) => {
                scene.hidden_elements.insert(e);
                scene.select(None);
                scene.touch();
            }
            Cmd::BoxAround(e) => {
                let b = scene.bounds_of(e);
                if b.is_valid() {
                    let pad = (Vec3::from(b.size()).length() * 0.05).max(0.05);
                    self.section = SectionMode::Box {
                        min: (Vec3::from(b.min) - Vec3::splat(pad)).to_array(),
                        max: (Vec3::from(b.max) + Vec3::splat(pad)).to_array(),
                    };
                    self.open_section_panel = true;
                }
            }
            Cmd::ShowAll => scene.show_all(),
            Cmd::AlphaElement(e, a) => {
                for t in scene.model.descendants(e) {
                    match a {
                        Some(a) => scene.element_transparency.insert(t, a),
                        None => scene.element_transparency.remove(&t),
                    };
                }
                scene.touch();
            }
            Cmd::IsolateSelection => {
                scene.isolated = Some(scene.selection_elements().into_iter().collect());
                scene.touch();
            }
            Cmd::HideSelection => {
                scene.hidden_elements.extend(scene.selection_elements());
                scene.select(None);
                scene.touch();
            }
            Cmd::GhostSelection => {
                for e in scene.selection_elements() {
                    scene.element_transparency.insert(e, GHOST);
                }
                scene.select(None);
                scene.touch();
            }
            // Màu áp cho cả phần tử con (cụm lắp ghép Tekla: dầm + bản mã + bu lông).
            Cmd::ColorElement(e, c) => {
                for t in scene.model.descendants(e) {
                    match c {
                        Some(c) => scene.element_colors.insert(t, c),
                        None => scene.element_colors.remove(&t),
                    };
                }
                scene.touch();
            }
            Cmd::ColorSelection(c) => {
                for s in scene.selection_elements() {
                    for t in scene.model.descendants(s) {
                        match c {
                            Some(c) => scene.element_colors.insert(t, c),
                            None => scene.element_colors.remove(&t),
                        };
                    }
                }
                scene.touch();
            }
            Cmd::AlphaSelection(a) => {
                for s in scene.selection_elements() {
                    for t in scene.model.descendants(s) {
                        match a {
                            Some(a) => scene.element_transparency.insert(t, a),
                            None => scene.element_transparency.remove(&t),
                        };
                    }
                }
                scene.touch();
            }
            _ => {}
        }
    }
}

/// Các mục của menu "Trạng thái lắp dựng" (ngày: ngày đang chọn trong tab Công trường).
fn erection_menu(ui: &mut egui::Ui, date: &str, colors: [[u8; 3]; 3], list: Vec<ifc_core::ElementIndex>, cmd: &mut Option<Cmd>) {
    ui.weak(trf!("Ngày {}", crate::site::show_date(date)));
    for s in api_types::Stage::ALL {
        let c = colors[s as usize];
        if ui.button(egui::RichText::new(format!("● {}", tr(s.label()))).color(egui::Color32::from_rgb(c[0], c[1], c[2]))).clicked() {
            *cmd = Some(Cmd::Erection(list.clone(), Some(s)));
            ui.close();
        }
    }
    if ui.button(tr("Bỏ trạng thái")).clicked() {
        *cmd = Some(Cmd::Erection(list, None));
        ui.close();
    }
}
