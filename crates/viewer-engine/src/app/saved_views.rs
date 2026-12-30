//! Tab "View đã lưu": lưu, mở, đổi tên, xoá, chia sẻ view; ảnh nhỏ và ảnh lưu kèm view.

use super::*;

impl ViewerApp {
    /// Nội dung tab "View đã lưu" ở bảng trái: một lưới chung cho mọi view của dự án (bộ file
    /// đang mở và bộ file khác), theo thứ tự thêm vào; kéo thả ảnh để sắp xếp lại.
    pub(crate) fn views_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false; 2]).id_salt("saved-views").show(ui, |ui| self.views_tab_body(ui));
    }

    pub(super) fn views_tab_body(&mut self, ui: &mut egui::Ui) {
        let key = self.file_key().filter(|_| self.scene.is_some());
        let mut entries: Vec<(views::GridEntry, (f64, i64, u64), Option<f64>, Option<usize>, String)> = Vec::new();
        let uids: Vec<(String, usize, u64)> = self
            .views
            .by_file
            .iter()
            .flat_map(|(k, l)| l.iter().enumerate().map(move |(i, v)| (k.clone(), i, v.uid)))
            .collect();
        let ctx = ui.ctx().clone();
        for (k, i, uid) in uids {
            let tex = self.view_image_texture(&ctx, uid).map(|t| t.id());
            let Some(v) = self.views.by_file.get(&k).and_then(|l| l.get(i)) else { continue };
            let current = Some(&k) == key.as_ref();
            let e = views::GridEntry {
                uid,
                name: v.name.clone(),
                current,
                // Ảnh chụp lúc lưu; chưa có thì ảnh vẽ theo cảnh hiện tại (view của bộ file đang mở).
                image: tex.or(v.thumb),
                waiting: self.pending_view.as_ref().is_some_and(|(_, u)| *u == uid),
                files: if current { Vec::new() } else { views::key_files(&k).into_iter().map(|f| views::key_file_name(f).to_owned()).collect() },
            };
            entries.push((e, views::view_sort_key(v), v.order, current.then_some(i), k));
        }
        entries.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let grid: Vec<views::GridEntry> = entries.iter().map(|e| e.0.clone()).collect();
        let can_image = self.server.settings.accounts && self.server.settings.project > 0 && self.server.can_edit();
        let can_share = self.can_share_views();
        let Some(act) = views::grid_ui(ui, &grid, &mut self.view_grid, key.is_some(), can_image, can_share) else { return };
        let find = |uid: u64| entries.iter().find(|e| e.0.uid == uid);
        match act {
            views::GridAction::Save => self.view_action = Some(ViewAction::Save),
            views::GridAction::Open(uid) => match find(uid) {
                Some((_, _, _, Some(i), _)) => self.view_action = Some(ViewAction::Restore(*i)),
                Some((_, _, _, None, k)) => {
                    let k = k.clone();
                    self.open_view_files(k, uid);
                }
                None => {}
            },
            views::GridAction::Update(uid) => {
                if let Some((_, _, _, Some(i), _)) = find(uid) {
                    self.view_action = Some(ViewAction::Update(*i));
                }
            }
            views::GridAction::ProjectImage(uid) => {
                if let Some((_, _, _, Some(i), _)) = find(uid) {
                    self.view_action = Some(ViewAction::ProjectImage(*i));
                }
            }
            views::GridAction::Share(uid) => {
                if let Some(v) = self.views.by_file.values().flatten().find(|v| v.uid == uid) {
                    let (sid, name) = (v.server_id, v.name.clone());
                    self.share_view(sid, name);
                }
            }
            views::GridAction::Delete(uid) => self.delete_view_uid(uid),
            views::GridAction::Rename(uid, name) => self.rename_view_uid(uid, name),
            views::GridAction::Move { moved, target, after } => {
                let order: Vec<(u64, Option<f64>)> = entries.iter().map(|e| (e.0.uid, e.2)).collect();
                self.reorder_views(&order, moved, target, after);
            }
        }
        ui.ctx().request_repaint();
    }

    /// Kéo view `moved` tới cạnh view `target`: đổi `order` các view cần đổi rồi gửi lên server.
    fn reorder_views(&mut self, order: &[(u64, Option<f64>)], moved: u64, target: u64, after: bool) {
        let changes = views::reorder_views(order, moved, target, after);
        for (uid, o) in &changes {
            if let Some(v) = self.views.by_file.values_mut().flatten().find(|v| v.uid == *uid) {
                v.order = Some(*o);
            }
        }
        for (uid, _) in changes {
            self.push_view(uid);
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
                let mut v = SavedView::capture(name.clone(), &self.camera, self.section, scene);
                // View mới luôn ở cuối danh sách (sau cả các view đã được kéo thả sắp xếp).
                v.order = self.views.by_file.values().flatten().filter_map(|v| v.order).reduce(f64::max).map(|m| m.floor() + 1.0);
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
        // Ảnh lớn cho dashboard công ty: chỉ khi view thuộc dự án trên server và được sửa view.
        if self.site_project().is_some() && self.can_edit_shared(v.author_id) && !self.view_big_captures.iter().any(|(u, _)| *u == v.uid) {
            if let Some(c) = self.capture_view(v, rs, views::BIG_SIZE) {
                self.view_big_captures.push((v.uid, c));
            }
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
        let mut big = Vec::new();
        self.view_big_captures.retain(|(uid, c)| match c.try_take(&rs.device) {
            Some(rgba) => {
                big.push((*uid, views::encode_jpeg(&rgba, c.size(), 82)));
                false
            }
            None => true,
        });
        // Gắn cả ảnh nhỏ và khoá ảnh lớn trước, rồi gửi mỗi view một lần: hai lần gửi song song
        // có thể đến server sai thứ tự và lần thiếu ảnh ghi đè lần đủ ảnh.
        let mut push: Vec<u64> = Vec::new();
        for (uid, image) in done {
            let Some(image) = image else { continue };
            let Some(v) = self.views.by_file.values_mut().flatten().find(|v| v.uid == uid) else { continue };
            v.image = Some(image);
            push.push(uid);
        }
        let project = self.site_project();
        for (uid, jpeg) in big {
            let (Some(jpeg), Some(project)) = (jpeg, project) else { continue };
            let Some(v) = self.views.by_file.values_mut().flatten().find(|v| v.uid == uid) else { continue };
            let fresh = v.big.is_none();
            let key = v.big.get_or_insert_with(views::new_big_key).clone();
            self.io.put_view_image(&self.server.settings, project, &key, jpeg);
            // Khoá mới phải lưu vào view; ảnh nhỏ còn đang chụp thì để lần gửi của ảnh nhỏ mang theo.
            if fresh && !self.view_captures.iter().any(|(u, _)| *u == uid) {
                push.push(uid);
            }
        }
        push.sort_unstable();
        push.dedup();
        for uid in push {
            let author = self.views.by_file.values().flatten().find(|v| v.uid == uid).map(|v| v.author_id);
            if author.is_some_and(|a| self.can_edit_shared(a)) {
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
