//! Tab "View đã lưu": lưu, mở, đổi tên, xoá, chia sẻ view; ảnh nhỏ và ảnh lưu kèm view.

use super::*;

impl ViewerApp {
    /// Nội dung tab "View đã lưu" ở bảng trái: một vùng cuộn chung cho view của bộ file đang
    /// mở và view của bộ file khác (trước đây danh sách đầu chiếm hết chiều cao, che mất phần sau).
    pub(crate) fn views_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false; 2]).id_salt("saved-views").show(ui, |ui| self.views_tab_body(ui));
    }

    pub(super) fn views_tab_body(&mut self, ui: &mut egui::Ui) {
        let key = self.file_key().filter(|_| self.scene.is_some());
        match &key {
            Some(key) => {
                let can_image = self.server.settings.accounts && self.server.settings.project > 0 && self.server.can_edit();
                let can_share = self.can_share_views();
                let uids: Vec<u64> = self.views.by_file.get(key).map(|l| l.iter().map(|v| v.uid).collect()).unwrap_or_default();
                let ctx = ui.ctx().clone();
                let images: std::collections::HashMap<u64, egui::TextureId> =
                    uids.into_iter().filter_map(|u| self.view_image_texture(&ctx, u).map(|t| (u, t.id()))).collect();
                let list = self.views.by_file.entry(key.clone()).or_default();
                if let Some(a) = views::panel_ui(ui, list, &images, &mut self.strip, can_image, can_share) {
                    self.view_action = Some(a);
                    ui.ctx().request_repaint();
                }
            }
            None => {
                ui.weak(tr("Mở mô hình để lưu view."));
            }
        }
        // View lưu với bộ file khác (trong dự án: mọi view của dự án). Bấm để mở đúng các file
        // của view rồi khôi phục.
        let mut others: Vec<(String, u64, String)> = self
            .views
            .by_file
            .iter()
            .filter(|(k, _)| Some(*k) != key.as_ref())
            .flat_map(|(k, l)| l.iter().map(move |v| (k.clone(), v.uid, v.name.clone())))
            .collect();
        if others.is_empty() {
            if key.as_ref().is_some_and(|k| self.views.by_file.get(k).is_none_or(|l| l.is_empty())) {
                ui.weak(tr("Chưa có view nào."));
            }
            return;
        }
        others.sort_by(|a, b| a.2.to_lowercase().cmp(&b.2.to_lowercase()));
        ui.add_space(8.0);
        let busy = self.pending_view.clone();
        // Cùng lưới ảnh như view thường: ảnh lưu kèm view (chụp khi lưu); view cũ chưa có ảnh thì
        // hiện tên, ảnh có sau khi mở view đó một lần.
        let avail = ui.available_width();
        let cols = if avail >= 2.0 * 150.0 + 8.0 { 2 } else { 1 };
        let w = ((avail - 8.0 * (cols as f32 - 1.0)) / cols as f32).clamp(110.0, 260.0);
        let size = egui::vec2(w, w * views::THUMB.y / views::THUMB.x);
        let mut open = None;
        let mut delete = None;
        let mut rename = None;
        let mut share = None;
        let can_share = self.can_share_views();
        egui::Grid::new("other-views-grid").spacing([8.0, 8.0]).show(ui, |ui| {
            for (i, (k, uid, name)) in others.iter().enumerate() {
                let tex = self.view_image_texture(ui.ctx(), *uid);
                ui.vertical(|ui| {
                    ui.set_width(size.x);
                    let waiting = busy.as_ref().is_some_and(|(_, u)| u == uid);
                    let files: Vec<&str> = views::key_files(k).into_iter().map(views::key_file_name).collect();
                    let resp = match &tex {
                        Some(t) => ui.add(egui::Button::image(egui::Image::new((t.id(), size)).corner_radius(3.0))),
                        None => ui.add(egui::Button::new(format!("{} {name}", egui_phosphor::fill::CAMERA)).min_size(size)),
                    };
                    let resp = resp.on_hover_text(format!("{}\n\n{}", tr("Bấm để mở đúng các file của view rồi khôi phục góc nhìn."), files.join("\n")));
                    if waiting {
                        ui.put(egui::Rect::from_center_size(resp.rect.center(), egui::vec2(24.0, 24.0)), egui::Spinner::new());
                    }
                    if resp.clicked() && !waiting {
                        open = Some((k.clone(), *uid));
                    }
                    resp.context_menu(|ui| {
                        if ui.button(crate::icons::rich(tr("✏ Đổi tên"))).clicked() {
                            self.other_view_rename = Some((*uid, name.clone(), false));
                            ui.close();
                        }
                        if can_share && ui.button(crate::icons::rich(tr("🔗 Chia sẻ view…"))).clicked() {
                            share = Some(*uid);
                            ui.close();
                        }
                        if ui.button(crate::icons::rich(tr("🗑 Xoá"))).clicked() {
                            delete = Some(*uid);
                            ui.close();
                        }
                    });
                    match &mut self.other_view_rename {
                        Some((ru, text, focused)) if ru == uid => {
                            let r = ui.add(egui::TextEdit::singleline(text).desired_width(size.x));
                            let first = !*focused;
                            if first {
                                r.request_focus();
                                *focused = true;
                            }
                            let esc = ui.input(|k| k.key_pressed(egui::Key::Escape));
                            let enter = ui.input(|k| k.key_pressed(egui::Key::Enter));
                            if esc || enter || (!first && (r.lost_focus() || r.clicked_elsewhere())) {
                                let t = text.trim().to_owned();
                                if !esc && !t.is_empty() && &t != name {
                                    rename = Some((*uid, t));
                                }
                                self.other_view_rename = None;
                            }
                        }
                        _ => {
                            ui.horizontal(|ui| {
                                let r = ui
                                    .add(egui::Label::new(egui::RichText::new(name)).truncate().sense(egui::Sense::click()))
                                    .on_hover_cursor(egui::CursorIcon::Text)
                                    .on_hover_text(tr("Bấm để đổi tên"));
                                if r.clicked() {
                                    self.other_view_rename = Some((*uid, name.clone(), false));
                                }
                            });
                        }
                    }
                });
                if (i + 1) % cols == 0 {
                    ui.end_row();
                }
            }
        });
        if let Some((k, uid)) = open {
            self.open_view_files(k, uid);
        }
        if let Some(uid) = delete {
            self.delete_view_uid(uid);
        }
        if let Some(uid) = share {
            if let Some(v) = self.views.by_file.values().flatten().find(|v| v.uid == uid) {
                let (sid, name) = (v.server_id, v.name.clone());
                self.share_view(sid, name);
            }
        }
        if let Some((uid, name)) = rename {
            self.rename_view_uid(uid, name);
        }
    }

    /// Được tạo link chia sẻ view: Quản lý dự án trên server, có mạng.
    pub(crate) fn can_share_views(&self) -> bool {
        self.server.settings.accounts
            && self.server.settings.project > 0
            && !self.server.offline
            && !self.server.is_guest()
            && self.server.role() == Some(api_types::Role::Manager)
    }

    /// Ghi thêm vào view: ghi chú có hiện không, tô màu theo trạng thái lắp dựng.
    pub(super) fn capture_view_extras(&self, v: &mut SavedView) {
        v.notes = Some(self.notes.visible);
        v.site = Some(views::ViewSite { status: self.site.show_status, colors: self.site.colors });
        v.off_files = Some(self.dir.off_files());
    }

    /// Áp phần ghi thêm của view. View cũ không ghi ghi chú: giữ nguyên; không ghi tô màu trạng
    /// thái: lúc lưu chưa có tô màu này, nên mở view thì tắt (màu gốc của mô hình).
    pub(super) fn restore_view_extras(&mut self, v: &SavedView) {
        if let Some(on) = v.notes {
            self.notes.visible = on;
        }
        match v.site {
            Some(s) => {
                self.site.show_status = s.status;
                if s.status {
                    self.site.colors = s.colors;
                    self.site.sim = false;
                }
            }
            None => self.site.show_status = false,
        }
        // Con mắt trong Directory như lúc lưu (view cũ: bật mọi file của view).
        self.dir.apply_off_files(v.off_files.as_deref().unwrap_or_default());
        if let Some(scene) = &mut self.scene {
            scene.hidden_ranges = self.dir.hidden_ranges();
            scene.touch();
        }
    }

    /// Mở cửa sổ chia sẻ view (cần view đã lên server và quyền Quản lý dự án).
    pub(super) fn share_view(&mut self, server_id: Option<i64>, name: String) {
        match server_id {
            Some(id) => self.site.share_view = Some((id, name)),
            None => self.notify(tr("View chưa lên server: chờ một chút rồi thử lại"), true),
        }
    }

    /// Link `?share=…&view=…`: khi danh sách file và view của dự án đã có, mở đúng view đó.
    pub(super) fn share_view_tick(&mut self) {
        let Some(sid) = self.server.pending_share_view else { return };
        if !self.server.in_project || self.dir.files.is_empty() || self.pending_view.is_some() {
            return;
        }
        let found = self.views.by_file.iter().find_map(|(k, l)| l.iter().find(|v| v.server_id == Some(sid)).map(|v| (k.clone(), v.uid)));
        if let Some((k, uid)) = found {
            self.server.pending_share_view = None;
            self.open_view_files(k, uid);
        }
    }

    /// Xoá view `uid` (ở bất kỳ bộ file nào).
    pub(super) fn delete_view_uid(&mut self, uid: u64) {
        let Some(v) = self.views.by_file.values().flatten().find(|v| v.uid == uid) else { return };
        if !self.can_edit_shared(v.author_id) {
            return self.notify(tr("Chỉ người tạo view hoặc người Sửa mới xoá được"), true);
        }
        let mut removed = None;
        for list in self.views.by_file.values_mut() {
            if let Some(i) = list.iter().position(|v| v.uid == uid) {
                removed = Some(list.remove(i));
                break;
            }
        }
        self.views.by_file.retain(|_, l| !l.is_empty());
        self.view_images.remove(&uid);
        if let Some(v) = removed {
            self.push_delete(v.server_id);
        }
    }

    /// Đổi tên view `uid` (ở bất kỳ bộ file nào).
    pub(super) fn rename_view_uid(&mut self, uid: u64, name: String) {
        let Some(v) = self.views.by_file.values().flatten().find(|v| v.uid == uid) else { return };
        if !self.can_edit_shared(v.author_id) {
            return self.notify(tr("Chỉ người tạo view hoặc người Sửa mới đổi tên được"), true);
        }
        if let Some(v) = self.views.by_file.values_mut().flatten().find(|v| v.uid == uid) {
            v.name = name;
        }
        self.push_view(uid);
    }

    /// Texture của ảnh lưu kèm view `uid` (tạo lại khi ảnh đổi).
    pub(super) fn view_image_texture(&mut self, ctx: &egui::Context, uid: u64) -> Option<egui::TextureHandle> {
        let image = self.views.by_file.values().flatten().find(|v| v.uid == uid)?.image.as_ref()?;
        if let Some((len, t)) = self.view_images.get(&uid) {
            if *len == image.len() {
                return Some(t.clone());
            }
        }
        let img = views::decode_image(image)?;
        let t = ctx.load_texture(format!("view-image-{uid}"), img, egui::TextureOptions::LINEAR);
        self.view_images.insert(uid, (image.len(), t.clone()));
        Some(t)
    }

    /// Mở view `uid` (lưu với bộ file `key`): nạp đúng các file đó (bỏ các file khác khỏi cảnh)
    /// rồi khôi phục khi đã nạp xong.
    pub(super) fn open_view_files(&mut self, key: String, uid: u64) {
        let want = views::key_files(&key);
        let mut ids = Vec::new();
        for entry in &want {
            match self.dir.files.iter().find(|f| views::file_key(&f.name, f.size) == *entry) {
                Some(f) => ids.push(f.id),
                None => {
                    return self.notify(trf!("Không có file {} trong danh sách: không mở được view này", views::key_file_name(entry)), true);
                }
            }
        }
        for f in &self.dir.files {
            if f.part.is_some() && !ids.contains(&f.id) {
                self.dir_actions.push(DirAction::Unload(f.id));
            }
        }
        for id in &ids {
            if let Some(f) = self.dir.file_mut(*id) {
                f.visible = true;
                if f.part.is_none() {
                    self.dir_actions.push(DirAction::Reload(*id));
                }
            }
        }
        self.dir_actions.push(DirAction::VisibilityChanged);
        self.pending_view = Some((key, uid));
    }

    /// Đã nạp đủ file của view đang chờ: khôi phục view (đổi chỉ số nếu thứ tự nạp khác).
    pub(super) fn finish_pending_view(&mut self) {
        let Some((key, uid)) = self.pending_view.clone() else { return };
        let want = views::key_files(&key);
        let mut now = Vec::new();
        for entry in &want {
            match self.dir.files.iter().find(|f| views::file_key(&f.name, f.size) == *entry) {
                Some(f) => match &f.part {
                    Some(p) => now.push(p.elements.clone()),
                    None => return,
                },
                None => {
                    self.pending_view = None;
                    return;
                }
            }
        }
        if self.dir.loaded().count() != want.len() {
            return;
        }
        self.pending_view = None;
        let Some(v) = self.views.by_file.get(&key).and_then(|l| l.iter().find(|v| v.uid == uid)).cloned() else { return };
        let Some(scene) = &mut self.scene else { return };
        v.restore_mapped(&mut self.camera, &mut self.section, scene, &|i| views::remap_index(i, &now));
        self.restore_view_extras(&v);
        self.notify(trf!("Đã mở view \"{}\"", v.name), false);
    }

    /// Thực hiện thao tác trên dải view.
    pub(super) fn apply_view_action(&mut self, action: ViewAction, frame: &eframe::Frame, ppp: f32) {
        let Some(key) = self.file_key() else { return };
        let rs = frame.wgpu_render_state();
        match action {
            ViewAction::Save => {
                let Some(scene) = &self.scene else { return };
                // Tên mặc định không trùng với view nào của dự án, kể cả view của bộ file khác.
                let name = views::next_view_name(self.views.by_file.values().flatten().map(|v| v.name.as_str()));
                let list = self.views.by_file.entry(key.clone()).or_default();
                let mut v = SavedView::capture(name.clone(), &self.camera, self.section, scene);
                let ranges = self.dir.key_ranges();
                v.map_indices(&|i| views::to_key_index(i, &ranges));
                self.capture_view_extras(&mut v);
                v.thumb = self.render_thumb(&v, rs, ppp);
                let uid = v.uid;
                self.queue_view_image(&v, rs);
                self.views.by_file.entry(key).or_default().push(v);
                self.push_view(uid);
                self.notify(trf!("Đã lưu \"{name}\""; name = name), false);
            }
            ViewAction::Restore(i) => {
                let Some(scene) = &mut self.scene else { return };
                if let Some(v) = self.views.by_file.get(&key).and_then(|l| l.get(i)).cloned() {
                    let ranges = self.dir.key_ranges();
                    v.restore_mapped(&mut self.camera, &mut self.section, scene, &|i| views::remap_index(i, &ranges));
                    self.restore_view_extras(&v);
                }
            }
            ViewAction::Share(i) => {
                if let Some(v) = self.views.by_file.get(&key).and_then(|l| l.get(i)) {
                    self.share_view(v.server_id, v.name.clone());
                }
            }
            ViewAction::Thumb(i) => {
                // Vẽ ảnh thu nhỏ còn thiếu (view lưu từ lần mở trước).
                let Some(v) = self.views.by_file.get(&key).and_then(|l| l.get(i)).cloned() else { return };
                let thumb = self.render_thumb(&v, rs, ppp);
                if thumb.is_some() && v.image.is_none() {
                    // View cũ chưa có ảnh lưu kèm: chụp luôn để máy khác cũng thấy ảnh.
                    self.queue_view_image(&v, rs);
                }
                if let Some(slot) = self.views.by_file.get_mut(&key).and_then(|l| l.get_mut(i)) {
                    slot.thumb_failed = thumb.is_none();
                    slot.thumb = thumb;
                }
            }
            ViewAction::Update(i) => {
                let Some(scene) = &self.scene else { return };
                let Some(old) = self.views.by_file.get(&key).and_then(|l| l.get(i)).cloned() else { return };
                if !self.can_edit_shared(old.author_id) {
                    return self.notify(tr("Chỉ người tạo view hoặc người Sửa mới cập nhật được"), true);
                }
                let mut v = SavedView::capture(old.name.clone(), &self.camera, self.section, scene);
                let ranges = self.dir.key_ranges();
                v.map_indices(&|i| views::to_key_index(i, &ranges));
                self.capture_view_extras(&mut v);
                v.thumb = self.render_thumb(&v, rs, ppp);
                (v.uid, v.server_id, v.author, v.author_id) = (old.uid, old.server_id, old.author.clone(), old.author_id);
                self.queue_view_image(&v, rs);
                if let (Some(id), Some(rs)) = (old.thumb, rs) {
                    GpuScene::free_thumbnail(rs, id);
                }
                if let Some(slot) = self.views.by_file.get_mut(&key).and_then(|l| l.get_mut(i)) {
                    *slot = v;
                }
                self.push_view(old.uid);
                self.notify(trf!("Đã cập nhật \"{}\"", old.name), false);
            }
            ViewAction::Delete(i) => {
                let author = self.views.by_file.get(&key).and_then(|l| l.get(i)).map(|v| v.author_id);
                if author.is_some_and(|a| !self.can_edit_shared(a)) {
                    return self.notify(tr("Chỉ người tạo view hoặc người Sửa mới xoá được"), true);
                }
                if let Some(list) = self.views.by_file.get_mut(&key) {
                    if i < list.len() {
                        let v = list.remove(i);
                        if let (Some(id), Some(rs)) = (v.thumb, rs) {
                            GpuScene::free_thumbnail(rs, id);
                        }
                        self.push_delete(v.server_id);
                    }
                }
            }
            ViewAction::ProjectImage(i) => {
                let Some(v) = self.views.by_file.get(&key).and_then(|l| l.get(i)).cloned() else { return };
                let project = self.server.settings.project;
                if let Some(c) = self.capture_view(&v, rs, PROJECT_IMAGE) {
                    self.project_capture = Some((project, c));
                    self.notify(tr("Đang lưu ảnh dự án…"), false);
                }
            }
            ViewAction::Rename(i, name) => {
                let author = self.views.by_file.get(&key).and_then(|l| l.get(i)).map(|v| v.author_id);
                if author.is_some_and(|a| !self.can_edit_shared(a)) {
                    return self.notify(tr("Chỉ người tạo view hoặc người Sửa mới đổi tên được"), true);
                }
                if let Some(v) = self.views.by_file.get_mut(&key).and_then(|l| l.get_mut(i)) {
                    v.name = name;
                    let uid = v.uid;
                    self.push_view(uid);
                }
            }
        }
    }

    /// Chụp view `v` thành ảnh (đọc từ GPU về), cho ảnh đại diện dự án.
    pub(super) fn capture_view(&mut self, v: &SavedView, rs: Option<&egui_wgpu::RenderState>, size: [u32; 2]) -> Option<crate::gpu::Capture> {
        let ranges = self.dir.key_ranges();
        let (Some(gpu), Some(rs), Some(scene)) = (&mut self.gpu, rs, &mut self.scene) else { return None };
        let current = SavedView::capture(String::new(), &self.camera, self.section, scene);
        let mut cam = self.camera.clone();
        let mut section = self.section;
        v.restore_mapped(&mut cam, &mut section, scene, &|i| views::remap_index(i, &ranges));
        if let Some(state) = scene.take_state_update() {
            gpu.write_state(&rs.queue, &state);
        }
        let g = make_globals(&cam, &section, size[0] as f32 / size[1] as f32);
        let c = gpu.capture(rs, size, &g, self.prefs.background.rgba());
        let (mut c2, mut s2) = (self.camera.clone(), self.section);
        current.restore(&mut c2, &mut s2, scene);
        Some(c)
    }

    /// Chụp ảnh nhỏ lưu kèm view `v` (đọc từ GPU về ở các khung hình sau).
    pub(super) fn queue_view_image(&mut self, v: &SavedView, rs: Option<&egui_wgpu::RenderState>) {
        if self.view_captures.iter().any(|(u, _)| *u == v.uid) {
            return;
        }
        if let Some(c) = self.capture_view(v, rs, views::IMAGE_SIZE) {
            self.view_captures.push((v.uid, c));
        }
    }

    /// Ảnh lưu kèm view đọc xong: nén JPEG, gắn vào view và gửi lên server (nếu được sửa view).
    pub(super) fn poll_view_captures(&mut self, frame: &eframe::Frame) {
        let Some(rs) = frame.wgpu_render_state() else { return };
        let mut done = Vec::new();
        self.view_captures.retain(|(uid, c)| match c.try_take(&rs.device) {
            Some(rgba) => {
                done.push((*uid, views::encode_image(&rgba, c.size())));
                false
            }
            None => true,
        });
        for (uid, image) in done {
            let Some(image) = image else { continue };
            let Some(v) = self.views.by_file.values_mut().flatten().find(|v| v.uid == uid) else { continue };
            v.image = Some(image);
            let author = v.author_id;
            if self.can_edit_shared(author) {
                self.push_view(uid);
            }
        }
    }

    /// Ảnh đang đọc từ GPU xong thì nén PNG và gửi lên server.
    pub(super) fn poll_project_capture(&mut self, frame: &eframe::Frame) {
        let Some((project, c)) = &self.project_capture else { return };
        let Some(rs) = frame.wgpu_render_state() else { return };
        let Some(rgba) = c.try_take(&rs.device) else {
            return;
        };
        let (project, size) = (*project, c.size());
        self.project_capture = None;
        match encode_png(&rgba, size) {
            Ok(png) => self.io.put_project_image(&self.server.settings, project, png),
            Err(e) => self.notify(trf!("Không tạo được ảnh: {e}"; e = e), true),
        }
    }

    /// Vẽ ảnh thu nhỏ cho view `v`: tạm áp trạng thái ẩn/hiện của view, vẽ, rồi trả lại như cũ.
    pub(super) fn render_thumb(&mut self, v: &SavedView, rs: Option<&egui_wgpu::RenderState>, ppp: f32) -> Option<egui::TextureId> {
        let ranges = self.dir.key_ranges();
        let (Some(gpu), Some(rs), Some(scene)) = (&mut self.gpu, rs, &mut self.scene) else { return None };
        let current = SavedView::capture(String::new(), &self.camera, self.section, scene);
        let mut cam = self.camera.clone();
        let mut section = self.section;
        v.restore_mapped(&mut cam, &mut section, scene, &|i| views::remap_index(i, &ranges));
        // View không tô màu theo trạng thái: vẽ ảnh với màu gốc (bỏ tạm lớp tô màu đang bật).
        let view_status = v.site.is_some_and(|s| s.status);
        let saved_overlay = if view_status { None } else { scene.take_layer(crate::scene::Layer::Site) };
        if let Some(state) = scene.take_state_update() {
            gpu.write_state(&rs.queue, &state);
        }
        let aspect = views::THUMB.x / views::THUMB.y;
        let g = make_globals(&cam, &section, aspect);
        let size = [(views::THUMB.x * ppp * 1.5) as u32, (views::THUMB.y * ppp * 1.5) as u32];
        let id = gpu.render_thumbnail(rs, size, &g, self.prefs.background.rgba());
        // Trả lại trạng thái hiện tại (khung hình chính sẽ ghi lại texture trạng thái).
        let (mut c2, mut s2) = (self.camera.clone(), self.section);
        if saved_overlay.is_some() {
            scene.set_layer(crate::scene::Layer::Site, saved_overlay);
        }
        current.restore(&mut c2, &mut s2, scene);
        Some(id)
    }
}
