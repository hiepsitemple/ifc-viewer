//! Khung nhìn 3D: vẽ, chuột / cảm ứng, chọn bằng khung, trục toạ độ.

use super::*;

impl ViewerApp {
    /// Viewport 3D: vẽ mô hình và xử lý chuột/cảm ứng.
    pub(super) fn viewport(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let rect = ui.available_rect_before_wrap();
        self.last_viewport = rect;
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let aspect = rect.aspect_ratio().max(0.01);
        // ViewCube đăng ký sau khung nhìn nên nằm trên, nhận chuột trước.
        let cube_rect = crate::viewcube::rect(rect);
        let cube = ui.interact(cube_rect, ui.make_persistent_id("viewcube"), Sense::click_and_drag());
        let home_rect = crate::viewcube::home_rect(rect);
        let cube_hover = cube.hover_pos().or(cube.interact_pointer_pos());
        let home_hot = cube_hover.is_some_and(|p| home_rect.contains(p));
        let cube_dir = cube_hover.filter(|_| !home_hot && !cube.dragged()).and_then(|p| crate::viewcube::pick(&self.camera.view(), cube_rect, p));
        if cube.dragged() {
            let d = cube.drag_delta();
            self.view_anim = None;
            self.camera.orbit(GVec2::new(d.x, d.y));
        } else if cube.clicked() {
            if home_hot {
                // Căn khung theo góc nhìn mặc định rồi xoay mượt tới đó.
                let def = OrbitCamera::default();
                let (yaw, pitch) = (self.camera.yaw, self.camera.pitch);
                self.camera.yaw = def.yaw;
                self.camera.pitch = def.pitch;
                self.fit_view();
                self.camera.yaw = yaw;
                self.camera.pitch = pitch;
                self.animate_to(def.yaw, def.pitch, ui.ctx());
            } else if let Some(d) = cube_dir {
                let (yaw, pitch) = crate::viewcube::angles(d, self.camera.yaw);
                self.animate_to(yaw, pitch, ui.ctx());
            }
        }
        if cube.hovered() {
            ui.ctx().set_cursor_icon(if cube_dir.is_some() || home_hot { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Grab });
        }
        self.step_view_anim(ui.ctx());

        if self.pending_fit && rect.width() > 10.0 {
            self.pending_fit = false;
            self.fit_view();
        }
        self.finish_restore();
        self.finish_version_compare();
        self.share_view_tick();
        self.finish_pending_view();

        // Thao tác trên dải view từ khung hình trước (cần GPU để vẽ ảnh thu nhỏ).
        if let Some(action) = self.view_action.take() {
            self.apply_view_action(action, frame, ui.ctx().pixels_per_point());
        }
        self.poll_photos();
        let picked = self.image_incoming.lock().ok().and_then(|mut g| g.take());
        if let Some((project, bytes)) = picked {
            match project_image_png(&bytes) {
                Ok(png) => {
                    self.notify(tr("Đang lưu ảnh dự án…"), false);
                    self.io.put_project_image(&self.server.settings, project, png);
                }
                Err(e) => self.notify(trf!("Không đọc được ảnh: {e}"; e = e), true),
            }
        }
        if self.project_capture.is_some() {
            self.poll_project_capture(frame);
            ui.ctx().request_repaint();
        }
        if !self.view_captures.is_empty() || !self.view_big_captures.is_empty() {
            self.poll_view_captures(frame);
            ui.ctx().request_repaint();
        }

        // ---- Thao tác ----
        let vp = self.camera.view_proj(aspect);
        let bounds = self.scene.as_ref().map(|s| s.geometry.bounds);
        let ndc_of = |p: Pos2| GVec2::new((p.x - rect.left()) / rect.width() * 2.0 - 1.0, 1.0 - (p.y - rect.top()) / rect.height() * 2.0);
        // Cảm ứng: một ngón kéo = xoay, hai ngón = chụm zoom / kéo dời (xem bên dưới).
        let (touching, two_fingers) = ui.input(|i| (i.any_touches(), i.multi_touch().is_some()));
        if touching {
            self.touch_ui = true;
        }
        let (primary, secondary, middle, shift, hover, press_origin) = ui.input(|i| {
            (
                i.pointer.button_down(egui::PointerButton::Primary),
                i.pointer.button_down(egui::PointerButton::Secondary),
                i.pointer.button_down(egui::PointerButton::Middle),
                i.modifiers.shift,
                i.pointer.hover_pos(),
                i.pointer.press_origin(),
            )
        });

        // Tay nắm mặt cắt: bắt đầu kéo nếu nhấn trúng tay nắm.
        if response.drag_started_by(egui::PointerButton::Primary) && !shift && self.notes.visible {
            self.note_drag = press_origin.and_then(|o| self.note_hits.label_at(o));
        }
        if response.drag_started_by(egui::PointerButton::Primary) && !shift && self.note_drag.is_none() {
            if let (Some(b), Some(o)) = (bounds, press_origin) {
                self.gizmo_drag = gizmo::hit(&self.section, &b, &vp, rect, o);
                if self.gizmo_drag.is_some() {
                    self.section_selected = true;
                }
            }
            // Không trúng tay nắm / ghi chú: kéo chuột trái = quét chọn vùng.
            if self.gizmo_drag.is_none() && !self.cut_tool && self.measure.tool.is_none() && self.scene.is_some() && !touching {
                self.box_select = press_origin;
            }
        }
        let hot = match (self.gizmo_drag, bounds, hover) {
            (Some(h), ..) => Some(h),
            (None, Some(b), Some(p)) if response.hovered() => gizmo::hit(&self.section, &b, &vp, rect, p),
            _ => None,
        };

        if let (true, Some(id)) = (response.dragged(), self.note_drag) {
            let d = response.drag_delta();
            let key = self.file_key();
            if let Some(n) = self.notes.list_mut(&key).and_then(|l| l.iter_mut().find(|n| n.id == id)) {
                n.offset[0] += d.x;
                n.offset[1] += d.y;
            }
        } else if response.dragged() && self.box_select.is_none() {
            let d = response.drag_delta();
            match (self.gizmo_drag, bounds) {
                (Some(h), Some(b)) => gizmo::drag(&mut self.section, h, &b, &vp, rect, d),
                _ => {
                    // Chuột phải: xoay · chuột giữa hoặc Shift + kéo: dời.
                    let d = GVec2::new(d.x, d.y);
                    if touching {
                        if !two_fingers {
                            self.view_anim = None;
                            self.camera.orbit(d * self.prefs.orbit_speed);
                        }
                    } else if middle || (shift && (primary || secondary)) {
                        self.camera.pan(d, rect.height());
                    } else if secondary {
                        self.view_anim = None;
                        self.camera.orbit(d * self.prefs.orbit_speed);
                    }
                }
            }
        }
        // Khung quét chọn đang kéo (trái → phải: chọn phần tử nằm trọn trong khung;
        // phải → trái: chọn cả phần tử chạm khung).
        let box_rect = match (self.box_select, response.interact_pointer_pos().or(hover)) {
            (Some(a), Some(b)) => Some((Rect::from_two_pos(a, b), b.x < a.x)),
            _ => None,
        };
        if response.drag_stopped() {
            if let (Some((r, crossing)), Some(scene)) = (box_rect.filter(|_| self.box_select.is_some()), &mut self.scene) {
                if r.width() > 3.0 || r.height() > 3.0 {
                    let mut list = box_pick(scene, &vp, rect, r, crossing, &self.section.planes());
                    if self.prefs.select_assemblies {
                        list = list.into_iter().map(|e| scene.assembly_of(e)).collect();
                        list.sort_unstable();
                        list.dedup();
                    }
                    let add = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
                    scene.select_many(list, add);
                    self.dir.selected_files.clear();
                }
            }
            self.box_select = None;
            self.gizmo_drag = None;
            if let Some(id) = self.note_drag.take() {
                self.push_note(id);
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) && !response.drag_stopped() {
            self.box_select = None;
        }
        if self.gizmo_drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if hot.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        } else if self.note_drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
        } else if (self.cut_tool || self.measure.tool.is_some()) && response.hovered() {
            // Con trỏ (cái kéo / dấu thập) được vẽ riêng (xem phần vẽ bên dưới).
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        }
        // Công cụ đo: bắt điểm dưới chuột (chỉ tính lại khi chuột hoặc camera đổi).
        let measure_snap = match (self.measure.tool.is_some() && hot.is_none() && self.gizmo_drag.is_none(), hover, &self.scene) {
            (true, Some(p), Some(scene)) if response.hovered() => {
                let ndc = ndc_of(p);
                let ray = self.camera.ray(ndc, aspect);
                let (camera, section) = (&self.camera, &self.section);
                self.measure.update_hover(p, vp, rect, ray, || pick_scene(scene, camera, section, ndc, aspect), &scene.geometry, &scene.pick)
            }
            _ => {
                self.measure.clear_hover();
                None
            }
        };
        // Công cụ kéo cắt: tìm bề mặt dưới chuột để xem trước (chỉ tính lại khi chuột di chuyển).
        let cut_preview = match (self.cut_tool && hot.is_none() && self.gizmo_drag.is_none(), hover) {
            (true, Some(p)) if response.hovered() => {
                let stale = self.cut_hover.is_none_or(|(q, _, vp0)| q != p || vp0 != vp);
                if stale {
                    let hit = self.pick_at(ndc_of(p), aspect);
                    self.cut_hover = Some((p, hit, vp));
                }
                self.cut_hover.map(|(p, hit, _)| (p, hit))
            }
            _ => None,
        };

        // Cảm ứng: chụm hai ngón để zoom, kéo hai ngón để pan.
        if let Some(touch) = ui.input(|i| i.multi_touch()) {
            if response.contains_pointer() {
                self.camera.zoom(1.0 / touch.zoom_delta.max(0.01), None);
                let t = touch.translation_delta;
                self.camera.pan(GVec2::new(t.x, t.y), rect.height());
            }
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                let toward = hover.and_then(|p| self.pick_at(ndc_of(p), aspect).map(|h| h.point));
                let dir = if self.prefs.invert_zoom { 1.0 } else { -1.0 };
                self.camera.zoom((dir * scroll * 0.0015 * self.prefs.zoom_speed).exp(), toward);
            }
        }
        // Rê chuột lên nét viền mặt cắt: báo có thể bấm chọn.
        let on_outline = !self.cut_tool
            && hot.is_none()
            && response.hovered()
            && matches!((bounds, hover), (Some(b), Some(p)) if gizmo::hit_outline(&self.section, &b, &vp, rect, p));
        if on_outline && self.gizmo_drag.is_none() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        // Bấm nút ✖ của phép đo / ghi chú, hoặc bấm khi đang đo.
        let mut consumed = false;
        if let (true, Some(p)) = (response.clicked(), response.interact_pointer_pos()) {
            if let Some(i) = self.measure.delete_at(p) {
                self.measure.items.remove(i);
                consumed = true;
            } else if let Some(id) = self.notes.visible.then(|| self.note_hits.delete_at(p)).flatten() {
                self.delete_note(id);
                consumed = true;
            } else if self.measure.tool.is_some() && hot.is_none() {
                if let Some(msg) = self.measure.click(measure_snap) {
                    self.notify(msg, false);
                }
                consumed = true;
            }
        }
        if consumed {
        } else if response.clicked() && (hot.is_some() || on_outline) {
            self.section_selected = true;
        } else if response.clicked() {
            self.section_selected = false;
            if let Some(pos) = response.interact_pointer_pos() {
                let hit = self.pick_at(ndc_of(pos), aspect);
                if self.cut_tool {
                    match hit {
                        Some(h) => {
                            self.section = SectionMode::from_pick(h.point, h.normal);
                            self.cut_tool = false;
                            self.open_section_panel = true;
                            self.notify(tr("Đã đặt mặt cắt. Kéo tay nắm tròn để dịch mặt cắt."), false);
                        }
                        None => self.notify(tr("Bấm trúng bề mặt mô hình để đặt mặt cắt (Esc để huỷ)."), false),
                    }
                } else {
                    let hit = hit.map(|h| h.element);
                    let hit = match (&self.scene, self.prefs.select_assemblies) {
                        (Some(scene), true) => hit.map(|e| scene.assembly_of(e)),
                        _ => hit,
                    };
                    let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
                    match (ctrl, hit, &mut self.scene) {
                        // Giữ Ctrl + bấm: thêm / bỏ phần tử khỏi lựa chọn.
                        (true, Some(e), Some(scene)) => {
                            scene.toggle_select(e);
                            self.dir.selected_files.clear();
                        }
                        (true, None, _) => {}
                        _ => self.set_selection(hit),
                    }
                    if hit.is_some() {
                        self.reveal = hit;
                    }
                }
            }
        }
        let note_under = hover.filter(|_| self.notes.visible).and_then(|p| self.note_hits.label_at(p));
        if response.double_clicked() && note_under.is_some() {
            let key = self.file_key();
            if let Some(n) = self.notes.list(&key).iter().find(|n| Some(n.id) == note_under).cloned() {
                self.note_editor.edit(&n);
            }
        } else if response.double_clicked() && !self.cut_tool && self.measure.tool.is_none() {
            self.fit_view();
        }

        // ---- Menu chuột phải (màn hình cảm ứng: chạm giữ) ----
        if response.secondary_clicked() || response.long_touched() {
            let pos = response.interact_pointer_pos().or(hover);
            let hit = pos.and_then(|p| self.pick_at(ndc_of(p), aspect));
            // Phần tử đang chọn (lựa chọn nhiều: phần tử chính, hoặc phần tử đầu tiên).
            let current = self.scene.as_ref().and_then(|s| {
                s.selected.filter(|&e| s.is_selected(e)).or_else(|| s.selection_elements().first().copied())
            });
            match hit {
                Some(h) => {
                    // Bấm phải vào phần đang chọn (kể cả cấu kiện con của một cụm đang chọn):
                    // giữ nguyên lựa chọn, menu dành cho phần tử đang chọn chứa nó.
                    let owner = self.scene.as_ref().and_then(|s| s.selected_owner(h.element));
                    let element = match owner {
                        Some(o) => o,
                        None => {
                            let e = match (&self.scene, self.prefs.select_assemblies) {
                                (Some(s), true) => s.assembly_of(h.element),
                                _ => h.element,
                            };
                            self.set_selection(Some(e));
                            e
                        }
                    };
                    self.context = Some(ContextTarget { element: Some(element), point: h.point, normal: h.normal, picked: true });
                    self.reveal = Some(element);
                }
                // Bấm phải ra chỗ trống nhưng đang có lựa chọn: menu dành cho lựa chọn đó.
                None => {
                    let point = current
                        .and_then(|e| self.scene.as_ref().map(|s| s.bounds_of(e)))
                        .filter(|b| b.is_valid())
                        .map(|b| Vec3::from(b.center()))
                        .unwrap_or(Vec3::ZERO);
                    self.context = Some(ContextTarget { element: current, point, normal: Vec3::Z, picked: false });
                }
            }
        }
        let mut cmd = None;
        response.context_menu(|ui| cmd = self.context_menu(ui));
        if let Some(cmd) = cmd {
            self.run_cmd(cmd);
        }

        // ---- Vẽ ----
        let globals = self.globals(aspect);
        let painter = ui.painter_at(rect);
        let ghosting = self.scene.as_ref().is_some_and(|s| s.any_ghost());
        let (Some(gpu), Some(rs)) = (&mut self.gpu, frame.wgpu_render_state()) else {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, tr("Không khởi tạo được GPU"), egui::FontId::proportional(16.0), egui::Color32::RED);
            return;
        };
        if let Some(scene) = &mut self.scene {
            if let Some(state) = scene.take_state_update() {
                gpu.write_state(&rs.queue, &state);
            }
        }
        let ppp = ui.ctx().pixels_per_point();
        let size = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
        gpu.ghosting = ghosting;
        let tex = gpu.render(rs, size, &globals, self.prefs.background.rgba());
        painter.image(tex, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), egui::Color32::WHITE);

        if self.scene.is_none() && self.loading.is_none() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr("Kéo thả file .ifc vào đây\nhoặc bấm 👁 cạnh file trong tab 📁 Directory"),
                egui::FontId::proportional(16.0),
                if self.prefs.background.is_dark() { egui::Color32::from_gray(190) } else { egui::Color32::from_gray(110) },
            );
        }
        if let Some(b) = bounds {
            let selected = self.section_selected || hot.is_some() || on_outline;
            gizmo::draw(&painter, &self.section, &b, &vp, rect, hot, selected);
        }
        if let Some((pointer, hit)) = cut_preview {
            gizmo::draw_cut_preview(&painter, &vp, rect, pointer, hit.map(|h| (h.point, h.normal)));
        }
        if self.prefs.show_grid {
            if let Some(scene) = &self.scene {
                let levels = crate::grid::shown_levels(scene, &self.grid_levels);
                crate::grid::draw(&painter, scene, &vp, rect, self.prefs.background.is_dark(), &levels);
            }
        }
        if self.notes.visible {
            let key = self.file_key();
            let list = self.notes.list(&key).to_vec();
            crate::notes::draw(&painter, &list, &vp, rect, hover.filter(|_| response.hovered()), &mut self.note_hits);
        } else {
            self.note_hits = Default::default();
        }
        let z0 = self.z0();
        self.measure.draw(&painter, &vp, rect, hover.filter(|_| response.hovered()), z0);
        let banner = match self.measure.hint() {
            Some(h) => Some(trf!("{h} · Esc để thoát"; h = h)),
            None => self.cut_tool.then(|| tr("✂ Bấm lên một bề mặt để đặt mặt cắt tại đó · Esc để huỷ").to_owned()),
        };
        if let Some(text) = banner {
            let galley = painter.layout_no_wrap(text, egui::FontId::proportional(15.0), egui::Color32::WHITE);
            let r = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 22.0), galley.size() + Vec2::new(20.0, 10.0));
            painter.rect_filled(r, 6.0, egui::Color32::from_rgba_unmultiplied(30, 40, 60, 210));
            painter.galley(r.min + Vec2::new(10.0, 5.0), galley, egui::Color32::WHITE);
        }

        // View lưu từ lần trước chưa có ảnh thu nhỏ: vẽ dần khi tab "View đã lưu" đang mở,
        // mỗi khung hình một ảnh.
        if self.show_left && self.left_tab == LeftTab::Views && self.view_action.is_none() {
            if let Some(key) = self.file_key() {
                if let Some(i) = self.views.by_file.get(&key).and_then(|l| l.iter().position(|v| v.thumb.is_none() && !v.thumb_failed)) {
                    self.view_action = Some(ViewAction::Thumb(i));
                    ui.ctx().request_repaint();
                }
            }
        }
        draw_axes(&painter, rect, &self.camera, aspect);
        let dark = ui.visuals().dark_mode;
        if let Some((r, crossing)) = box_rect.filter(|_| self.box_select.is_some()) {
            // Giống AutoCAD: khung xanh lam (nằm trọn) / xanh lá nét đứt (chạm khung).
            let (fill, line) = if crossing {
                (egui::Color32::from_rgba_unmultiplied(60, 180, 80, 40), egui::Color32::from_rgb(40, 150, 60))
            } else {
                (egui::Color32::from_rgba_unmultiplied(60, 120, 230, 40), egui::Color32::from_rgb(40, 100, 220))
            };
            painter.rect_filled(r, 0.0, fill);
            if crossing {
                let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                for w in pts.windows(2) {
                    painter.extend(egui::Shape::dashed_line(&[w[0], w[1]], egui::Stroke::new(1.5, line), 6.0, 4.0));
                }
            } else {
                painter.rect_stroke(r, 0.0, egui::Stroke::new(1.5, line), egui::StrokeKind::Inside);
            }
        }
        if let Some(scene) = &self.scene {
            self.color_by.sync(&scene.model, !scene.element_colors.is_empty());
        }
        if let Some(legend) = &self.site.legend {
            if crate::colorby::draw_legend(ui, rect, legend) {
                self.site.show_status = false;
                self.site.sim = false;
            }
        } else if let Some(legend) = &self.color_by.legend {
            if crate::colorby::draw_legend(ui, rect, legend) {
                self.color_by.legend = None;
            }
        }
        crate::viewcube::draw(&painter, &self.camera.view(), cube_rect, cube_dir, dark);
        crate::viewcube::draw_home(&painter, home_rect, home_hot, dark);
        if home_hot {
            cube.on_hover_text(tr("Về góc nhìn mặc định"));
        }
    }

    /// Xoay camera mượt tới (yaw, pitch) trong khoảng 0,35 s.
    pub(crate) fn animate_to(&mut self, yaw: f32, pitch: f32, ctx: &egui::Context) {
        use std::f32::consts::TAU;
        // Đi đường ngắn nhất quanh trục Z.
        let mut from = self.camera.yaw % TAU;
        let mut to = yaw % TAU;
        if to - from > TAU / 2.0 {
            to -= TAU;
        } else if from - to > TAU / 2.0 {
            from -= TAU;
        }
        let now = ctx.input(|i| i.time);
        self.view_anim = Some(ViewAnim { from: (from, self.camera.pitch), to: (to, pitch), start: now });
        ctx.request_repaint();
    }

    pub(super) fn step_view_anim(&mut self, ctx: &egui::Context) {
        let Some(a) = self.view_anim else { return };
        let t = ((ctx.input(|i| i.time) - a.start) / 0.35).clamp(0.0, 1.0) as f32;
        let k = t * t * (3.0 - 2.0 * t);
        self.camera.yaw = a.from.0 + (a.to.0 - a.from.0) * k;
        self.camera.pitch = a.from.1 + (a.to.1 - a.from.1) * k;
        if t >= 1.0 {
            self.view_anim = None;
        } else {
            ctx.request_repaint();
        }
    }

    pub(super) fn pick_at(&self, ndc: GVec2, aspect: f32) -> Option<crate::picking::Hit> {
        pick_scene(self.scene.as_ref()?, &self.camera, &self.section, ndc, aspect)
    }

    pub(super) fn globals(&self, aspect: f32) -> Globals {
        let g = make_globals(&self.camera, &self.section, aspect);
        g
    }

    /// Cao độ gốc toạ độ của cảnh (m), để đổi z cảnh sang cao độ thật.
    pub(super) fn z0(&self) -> f64 {
        self.scene.as_ref().map_or(0.0, |s| s.geometry.origin[2])
    }
}

/// Chọn phần tử bằng khung: `crossing` = chạm khung là chọn, ngược lại phải nằm trọn trong
/// khung. Hộp bao chỉ dùng để loại nhanh; quyết định cuối cùng theo đúng các tam giác của
/// phần tử (hộp bao của dầm xiên, giằng chéo lớn hơn nhiều so với hình thật). Phần bị mặt
/// cắt bỏ đi không tính.
fn box_pick(scene: &Scene, vp: &glam::Mat4, viewport: Rect, sel: Rect, crossing: bool, clip: &crate::section::ClipPlanes) -> Vec<ifc_core::ElementIndex> {
    let to_screen = |p: Vec3| -> Option<Pos2> {
        let c = *vp * p.extend(1.0);
        if c.w <= 1e-6 {
            return None;
        }
        let n = c.truncate() / c.w;
        Some(Pos2::new(
            viewport.left() + (n.x + 1.0) * 0.5 * viewport.width(),
            viewport.top() + (1.0 - n.y) * 0.5 * viewport.height(),
        ))
    };
    let no_clip = clip.planes.is_empty();
    let mut out = Vec::new();
    for (i, b) in scene.geometry.element_bounds.iter().enumerate() {
        let e = i as ifc_core::ElementIndex;
        if !b.is_valid() || !scene.is_visible(e) || scene.transparency_of(e) >= 50 {
            continue;
        }
        let (lo, hi) = (Vec3::from(b.min), Vec3::from(b.max));
        let mut r = Rect::NOTHING;
        let mut behind = false;
        for k in 0..8 {
            let p = Vec3::new(
                if k & 1 == 0 { lo.x } else { hi.x },
                if k & 2 == 0 { lo.y } else { hi.y },
                if k & 4 == 0 { lo.z } else { hi.z },
            );
            match to_screen(p) {
                Some(s) => r.extend_with(s),
                None => behind = true,
            }
        }
        // Loại nhanh / nhận nhanh theo hộp bao.
        if !behind && !r.intersects(sel) {
            continue;
        }
        if !behind && no_clip && sel.contains_rect(r) {
            out.push(e);
            continue;
        }
        let hit = if crossing {
            scene.pick.any_triangle(&scene.geometry, e, |t| {
                if !no_clip && !t.iter().any(|&p| clip.keeps(p)) {
                    return false;
                }
                match (to_screen(t[0]), to_screen(t[1]), to_screen(t[2])) {
                    (Some(a), Some(b), Some(c)) => triangle_hits_rect([a, b, c], sel),
                    _ => false,
                }
            })
        } else {
            // Nằm trọn: mọi đỉnh còn lại (không bị cắt) đều ở trước camera và trong khung.
            let mut any = false;
            let outside = scene.pick.any_triangle(&scene.geometry, e, |t| {
                t.iter().any(|&p| {
                    if !no_clip && !clip.keeps(p) {
                        return false;
                    }
                    any = true;
                    !to_screen(p).is_some_and(|s| sel.contains(s))
                })
            });
            any && !outside
        };
        if hit {
            out.push(e);
        }
    }
    out
}

/// Tam giác (toạ độ màn hình) có chạm hình chữ nhật không.
fn triangle_hits_rect(t: [Pos2; 3], r: Rect) -> bool {
    if t.iter().any(|&p| r.contains(p)) {
        return true;
    }
    let tb = Rect::from_points(&t);
    if !tb.intersects(r) {
        return false;
    }
    let cross = |o: Pos2, a: Pos2, b: Pos2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    // Một góc khung nằm trong tam giác.
    let inside = |p: Pos2| {
        let (d1, d2, d3) = (cross(t[0], t[1], p), cross(t[1], t[2], p), cross(t[2], t[0], p));
        let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
        let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
        !(neg && pos)
    };
    if corners.iter().any(|&c| inside(c)) {
        return true;
    }
    // Cạnh tam giác cắt cạnh khung.
    let seg = |p1: Pos2, p2: Pos2, q1: Pos2, q2: Pos2| {
        let d1 = cross(q1, q2, p1);
        let d2 = cross(q1, q2, p2);
        let d3 = cross(p1, p2, q1);
        let d4 = cross(p1, p2, q2);
        (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0)
    };
    (0..3).any(|i| (0..4).any(|j| seg(t[i], t[(i + 1) % 3], corners[j], corners[(j + 1) % 4])))
}

/// Chọn đối tượng dưới điểm `ndc`. Phần tử trong suốt cho bấm xuyên qua; chỉ trúng chúng khi
/// phía sau không còn gì.
fn pick_scene(scene: &Scene, camera: &OrbitCamera, section: &SectionMode, ndc: GVec2, aspect: f32) -> Option<crate::picking::Hit> {
    let ray = camera.ray(ndc, aspect);
    let planes = section.planes();
    let solid = |e| scene.is_visible(e) && (scene.selected_owner(e).is_some() || scene.transparency_of(e) < 50);
    scene
        .pick
        .pick(&scene.geometry, ray, solid, &planes)
        .or_else(|| scene.pick.pick(&scene.geometry, ray, |e| scene.is_visible(e), &planes))
}

pub(super) fn make_globals(camera: &OrbitCamera, section: &SectionMode, aspect: f32) -> Globals {
    let clip = section.planes();
    let mut planes = [[0.0f32; 4]; MAX_PLANES];
    for (i, p) in clip.planes.iter().take(MAX_PLANES).enumerate() {
        planes[i] = p.to_array();
    }
    Globals {
        view_proj: camera.view_proj(aspect).to_cols_array_2d(),
        eye: camera.light_eye().extend(1.0).to_array(),
        planes,
        params: [clip.planes.len().min(MAX_PLANES) as u32, 0, 0, 0],
        highlight: HIGHLIGHT,
    }
}

/// Trục toạ độ nhỏ ở góc dưới trái.
fn draw_axes(painter: &egui::Painter, rect: Rect, cam: &OrbitCamera, _aspect: f32) {
    let view = cam.view();
    let origin = Pos2::new(rect.left() + 40.0, rect.bottom() - 40.0);
    for (axis, color, label) in [
        (Vec3::X, egui::Color32::from_rgb(220, 60, 60), "X"),
        (Vec3::Y, egui::Color32::from_rgb(60, 170, 60), "Y"),
        (Vec3::Z, egui::Color32::from_rgb(60, 90, 220), "Z"),
    ] {
        let d = view.transform_vector3(axis);
        let end = origin + Vec2::new(d.x, -d.y) * 28.0;
        painter.line_segment([origin, end], egui::Stroke::new(2.0, color));
        painter.text(end, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(13.0), color);
    }
}

#[cfg(test)]
mod box_tests {
    use super::triangle_hits_rect;
    use egui::{Pos2, Rect};

    #[test]
    fn a_long_diagonal_only_hits_boxes_it_actually_crosses() {
        // Thanh xiên mảnh từ (0,0) tới (100,100): hộp bao phủ cả khung (60..80, 10..30)
        // nhưng hình thật không đi qua đó.
        let t = [Pos2::new(0.0, 0.0), Pos2::new(100.0, 100.0), Pos2::new(101.0, 100.0)];
        assert!(!triangle_hits_rect(t, Rect::from_min_max(Pos2::new(60.0, 10.0), Pos2::new(80.0, 30.0))));
        // Khung cắt ngang qua thân thanh (không chứa đỉnh nào).
        assert!(triangle_hits_rect(t, Rect::from_min_max(Pos2::new(40.0, 45.0), Pos2::new(60.0, 55.0))));
        // Khung nằm hẳn bên trong một tam giác lớn.
        let big = [Pos2::new(0.0, 0.0), Pos2::new(200.0, 0.0), Pos2::new(0.0, 200.0)];
        assert!(triangle_hits_rect(big, Rect::from_min_max(Pos2::new(10.0, 10.0), Pos2::new(20.0, 20.0))));
    }
}
