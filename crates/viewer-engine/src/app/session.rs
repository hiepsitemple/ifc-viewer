//! Phiên làm việc theo dự án: dự án mở gần nhất, mở lại file, kho trong máy / offline, so sánh phiên bản.

use super::*;

impl ViewerApp {
    /// Khoá "lần mở gần nhất" của dự án `id` (âm: dự án chỉ trong máy).
    pub(crate) fn recent_key(&self, id: i64) -> String {
        let user = self.server.me.as_ref().map(|m| m.user.username.as_str()).unwrap_or("");
        format!("{}|{}|{}", self.server.settings.base_url, user, id)
    }

    /// Ghi lại lúc mở dự án `id`.
    pub(crate) fn touch_recent(&mut self, id: i64) {
        let k = self.recent_key(id);
        self.recent_projects.insert(k, crate::bcf::now());
    }

    /// Lần mở gần nhất của dự án `id` (0: chưa mở trên máy / trình duyệt này).
    pub(crate) fn last_opened(&self, id: i64) -> i64 {
        self.recent_projects.get(&self.recent_key(id)).copied().unwrap_or(0)
    }

    pub(super) fn session_key(&self) -> Option<String> {
        let s = &self.server.settings;
        if !s.accounts || s.project == 0 {
            return None;
        }
        let user = self.server.me.as_ref().map(|m| m.user.username.as_str()).unwrap_or("");
        Some(format!("{}|{}|{}", s.base_url, user, s.project))
    }

    /// Ghi nhớ file đang nạp và góc camera của dự án đang xem (chỉ khi đang trong dự án).
    pub(crate) fn remember_session(&mut self) {
        if !self.server.in_project || self.restoring.is_some() {
            return;
        }
        let Some(key) = self.session_key() else { return };
        let files: Vec<String> = self.dir.loaded().filter_map(|f| f.remote.clone()).collect();
        if files.is_empty() {
            self.sessions.remove(&key);
            return;
        }
        let camera = self.scene.as_ref().map(|_| crate::views::CameraState::of(&self.camera));
        let paint = self
            .scene
            .as_ref()
            .filter(|s| !s.element_colors.is_empty() || !s.element_transparency.is_empty())
            .zip(self.dir.key())
            .map(|(s, k)| {
                // Chỉ số theo thứ tự file của khoá (thứ tự nạp lần sau có thể khác).
                let ranges = self.dir.key_ranges();
                let mut p = crate::views::ViewPaint::capture(s);
                p.map_indices(&|i| crate::views::to_key_index(i, &ranges));
                (k, p)
            });
        let off_files = self.dir.off_files();
        self.sessions.insert(key, ProjectSession { files, camera, paint, off_files });
    }

    /// Mở dự án: chuẩn bị nạp lại phiên trước (chờ danh sách file của dự án).
    pub(crate) fn prepare_restore(&mut self, switching: bool) {
        self.restoring = None;
        if !switching && self.dir.loaded().next().is_some() {
            // Quay lại đúng dự án đang có mô hình: giữ nguyên.
            return;
        }
        if let Some(s) = self.session_key().and_then(|k| self.sessions.get(&k).cloned()) {
            self.restoring = Some((s, false));
        }
    }

    /// Danh sách file đã về: nạp các file của phiên trước còn trên NAS.
    pub(super) fn start_restore(&mut self) {
        let Some((session, started)) = &mut self.restoring else { return };
        if *started {
            return;
        }
        *started = true;
        let ids: Vec<u64> = session
            .files
            .iter()
            .filter_map(|k| self.dir.files.iter().find(|f| f.remote.as_deref() == Some(k.as_str()) && f.part.is_none()).map(|f| f.id))
            .collect();
        if ids.is_empty() {
            self.restoring = None;
            return;
        }
        session.files.retain(|k| self.dir.files.iter().any(|f| f.remote.as_deref() == Some(k.as_str())));
        for id in ids {
            self.dir_actions.push(crate::directory::DirAction::Reload(id));
        }
    }

    // -------------------------------------------------------------------
    // Kho dữ liệu trong máy và chế độ offline (bản desktop)
    // -------------------------------------------------------------------

    /// Trạng thái các file trong kho của cảnh đang xem.
    pub(super) fn local_files_state(&self) -> Vec<LocalFileState> {
        self.dir
            .files
            .iter()
            .filter_map(|f| {
                Some(LocalFileState {
                    stored: f.stored.clone()?,
                    name: f.name.clone(),
                    label: f.label.clone(),
                    folder: f.folder,
                    color: f.color,
                    transparency: f.transparency,
                    visible: f.visible,
                    loaded: f.part.is_some(),
                })
            })
            .collect()
    }

    /// Ghi danh sách file của dự án trong máy đang mở vào kho.
    pub(crate) fn save_local_project(&mut self) {
        let (Some(p), Some(uid)) = (self.server.local_project.clone(), self.server.me.as_ref().map(|m| m.user.id)) else { return };
        let files = self.local_files_state();
        self.store.save_local_project_files(&self.server.settings.base_url, uid, p.id, &files);
        if !self.layout_key.is_empty() {
            self.layouts.insert(self.layout_key.clone(), self.dir.layout());
        }
    }

    /// Mở một dự án trong máy: cảnh chỉ gồm các file của nó.
    pub(crate) fn open_local_project(&mut self, p: crate::store::LocalProject) {
        let Some(uid) = self.server.me.as_ref().map(|m| m.user.id) else { return };
        self.touch_recent(-p.id);
        self.leave_scene();
        self.server.in_project = false;
        self.server.local_project = Some(p.clone());
        self.switch_layout(format!("u{uid}-lp{}", p.id));
        let files: Vec<LocalFileState> = self.store.local_project_files(&self.server.settings.base_url, uid, p.id);
        self.restore_local_files(files);
        self.show_left = true;
        self.left_tab = LeftTab::Directory;
    }

    /// Bỏ mọi mô hình đang xem (trước khi mở dự án khác / về danh sách).
    pub(crate) fn leave_scene(&mut self) {
        if self.server.local_project.is_some() {
            self.save_local_project();
            self.store.gc_local();
        }
        self.server.local_project = None;
        let all: Vec<u64> = self.dir.files.iter().map(|f| f.id).collect();
        if !all.is_empty() {
            self.dir_actions.push(DirAction::Delete(all));
        }
    }

    /// Đưa các file trong máy (đã chép vào kho) của lần chạy trước vào tab Directory.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(super) fn restore_local_files(&mut self, list: Vec<LocalFileState>) {
        for s in list {
            let Some(entry) = self.store.local_entry(&s.stored) else { continue };
            let id = self.dir.new_id();
            let mut f = ModelFile::remote_unloaded(id, String::new(), s.name, entry.size as usize);
            f.remote = None;
            f.stored = Some(s.stored);
            f.label = s.label;
            f.folder = s.folder.filter(|fo| self.dir.folders.iter().any(|x| x.id == *fo));
            f.color = s.color;
            f.transparency = s.transparency;
            f.visible = s.visible;
            self.dir.files.push(f);
            if s.loaded {
                self.dir_actions.push(DirAction::Reload(id));
            }
        }
    }

    /// Mở file NAS `key`: dùng bản trong máy nếu còn mới (hoặc khi offline), ngược lại tải về.
    pub(crate) fn open_remote(&mut self, key: &str, add: bool, folder: Option<u64>) {
        let (settings, path) = self.server.settings.for_remote(key);
        let project = settings.accounts.then_some(settings.project);
        if let Some(entry) = self.store.remote_entry(&settings.base_url, project, path) {
            let same_project = !settings.accounts || settings.project == self.server.settings.project;
            let listed = self.server.files.iter().find(|f| f.path == path).filter(|_| same_project);
            let fresh = self.server.offline || entry.pending_upload || listed.is_some_and(|f| entry.matches(f));
            if fresh {
                if let Some(bytes) = self.store.read_remote(&settings.base_url, project, path) {
                    let name = path.rsplit('/').next().unwrap_or(path).to_owned();
                    let ctx = self.egui_ctx.clone();
                    self.open_bytes(name, bytes, Some(key.to_owned()), add, folder, &ctx);
                    return;
                }
            }
        }
        if self.server.offline {
            self.notify(trf!("Chưa có bản trong máy của {path}: cần kết nối server để tải về"; path = path), true);
            return;
        }
        self.server.busy = true;
        self.downloads += 1;
        // Web: thử hình dựng sẵn trên server trước (không phải tải IFC, không phải dựng hình).
        // Desktop tải file IFC (giữ bản offline trong máy) và tự dựng hình nhiều luồng.
        #[cfg(target_arch = "wasm32")]
        self.io.download_geometry(&settings, path, add, folder);
        #[cfg(not(target_arch = "wasm32"))]
        self.io.download(&settings, path, add, folder);
    }

    /// Có nên gửi hình đã dựng của file NAS `key` lên server: file của dự án đang mở trên server,
    /// người dùng có quyền Sửa (khách, người Xem, lúc offline thì không).
    pub(super) fn may_share_geometry(&self, key: Option<&str>) -> bool {
        let Some(key) = key else { return false };
        let s = &self.server.settings;
        if !s.accounts || self.server.offline || self.server.is_guest() || self.server.local_project.is_some() {
            return false;
        }
        s.for_remote(key).0.project == s.project && self.server.role().is_some_and(|r| r >= api_types::Role::Editor)
    }

    /// Gửi hình đã dựng (`body`: [`ifc_core::cache::encode_body`]) của file NAS `key` lên server
    /// nếu được Sửa trong thư mục chứa file. `known_missing`: server vừa báo chưa có, khỏi hỏi lại.
    pub(super) fn share_geometry(&mut self, key: &str, size: usize, body: Vec<u8>, known_missing: bool) {
        let folder = self.dir.files.iter().find(|f| f.remote.as_deref() == Some(key)).and_then(|f| f.folder);
        if !self.dir.can_edit_in(folder) {
            return;
        }
        let (settings, path) = self.server.settings.for_remote(key);
        self.io.put_geometry(&settings, path, size, body, !known_missing);
    }

    /// Vừa tải file NAS `key` về: giữ một bản trong kho (kèm kích thước / ngày sửa trên NAS).
    pub(super) fn keep_remote_copy(&mut self, key: &str, bytes: &[u8]) {
        if !self.store.enabled() || self.server.offline {
            return;
        }
        let (settings, path) = self.server.settings.for_remote(key);
        let project = settings.accounts.then_some(settings.project);
        let same_project = !settings.accounts || settings.project == self.server.settings.project;
        let server = self.server.files.iter().find(|f| f.path == path).filter(|_| same_project).map(|f| (f.size, f.modified));
        if let Some(e) = self.store.remote_entry(&settings.base_url, project, path) {
            if e.pending_upload {
                return;
            }
        }
        self.store.put_remote(&settings.base_url, project, path, bytes, server, false);
    }

    /// Không tới được server: dùng tài khoản và file đã lưu trong máy (nếu có). Trả về true khi
    /// đã vào chế độ offline.
    pub(crate) fn go_offline(&mut self) -> bool {
        let base = self.server.settings.base_url.clone();
        let Some(acc) = self.store.account(&base) else { return false };
        let first = !self.server.offline;
        self.server.offline = true;
        self.server.busy = false;
        self.server.info_checked = true;
        self.server.me_checked = true;
        self.server.settings.accounts = true;
        self.server.me = Some(acc.me);
        self.server.projects = acc.projects;
        self.cache_queue.clear();
        self.cache_busy = false;
        if first {
            self.notify(tr("Không kết nối được server: đang dùng bản trong máy (offline)"), true);
        }
        if self.server.in_project {
            self.files_from_store();
        }
        true
    }

    /// Danh sách file của dự án lấy từ kho (khi offline).
    pub(super) fn files_from_store(&mut self) {
        let s = &self.server.settings;
        let project = s.accounts.then_some(s.project);
        let entries = self.store.remote_entries(&s.base_url, project);
        self.server.files = entries
            .iter()
            .map(|e| api_types::FileEntry {
                path: e.path.clone(),
                name: e.name.clone(),
                size: e.server_size.unwrap_or(e.size),
                modified: e.server_modified,
            })
            .collect();
        let listed: Vec<(String, String, usize)> =
            self.server.files.iter().map(|f| (crate::io::remote_key(s, &f.path), f.name.clone(), f.size as usize)).collect();
        let (accounts, project) = (s.accounts, s.project);
        self.dir.sync_remote(&listed, |k| {
            let p = crate::io::split_remote(k).0;
            if accounts { p == Some(project) } else { p.is_none() }
        });
        self.server.busy = false;
        self.start_restore();
    }

    /// Có danh sách file mới từ NAS: dọn bản trong máy của file đã bị xoá, gửi file import lúc
    /// offline, và tải về các file đã đổi nếu dự án được ghim offline.
    pub(super) fn sync_store(&mut self) {
        if !self.store.enabled() {
            return;
        }
        let s = self.server.settings.clone();
        let project = s.accounts.then_some(s.project);
        // File chờ tải lên trùng tên với file đã có trên NAS (người khác vừa thêm): giữ bản trong
        // máy, báo người dùng thay vì ghi đè.
        for e in self.store.remote_entries(&s.base_url, project).into_iter().filter(|e| e.pending_upload) {
            if self.server.files.iter().any(|f| f.path == e.path) {
                self.notify(trf!("{path} đã có trên server: bản import lúc offline chưa được tải lên (vẫn giữ trong máy)"; path = e.path), true);
                continue;
            }
            if !self.can_write_remote() {
                continue;
            }
            if let Some(bytes) = self.store.read_remote(&s.base_url, project, &e.path) {
                self.notify(trf!("Đang tải lên server file import lúc offline: {path}"; path = e.path), false);
                self.server.busy = true;
                self.io.upload(&s, &e.path, bytes, false, None);
            }
        }
        let listed = self.server.files.clone();
        self.store.prune_remote(&s.base_url, project, &listed);
        if s.accounts && self.store.pinned(&s.base_url, s.project) {
            for f in &listed {
                let fresh = self.store.remote_entry(&s.base_url, project, &f.path).is_some_and(|e| e.matches(f));
                let key = crate::io::remote_key(&s, &f.path);
                if !fresh && !self.cache_queue.contains(&key) {
                    self.cache_queue.push_back(key);
                }
            }
            self.pump_cache();
        }
    }

    /// Tải file kế tiếp của dự án ghim về kho.
    pub(super) fn pump_cache(&mut self) {
        if self.cache_busy || self.server.offline {
            return;
        }
        if let Some(key) = self.cache_queue.pop_front() {
            self.cache_busy = true;
            let (settings, path) = self.server.settings.for_remote(&key);
            self.io.fetch_to_store(&settings, path);
        }
    }

    /// Ghim / bỏ ghim dự án đang mở: giữ bản mới nhất của mọi file trong máy.
    pub(crate) fn set_pinned(&mut self, on: bool) {
        let s = self.server.settings.clone();
        self.store.set_pinned(&s.base_url, s.project, on);
        if on {
            self.sync_store();
        } else {
            self.cache_queue.clear();
        }
    }

    /// Xoá bản trong máy của dự án đang mở.
    pub(crate) fn clear_project_store(&mut self) {
        let s = self.server.settings.clone();
        let pending = self.store.remote_entries(&s.base_url, Some(s.project)).iter().filter(|e| e.pending_upload).count();
        if pending > 0 {
            self.notify(trf!("Còn {n} file import lúc offline chưa tải lên server: chưa xoá"; n = pending), true);
            return;
        }
        let queued = self.outbox_len();
        if queued > 0 {
            self.notify(trf!("Còn {n} thay đổi lúc offline chưa gửi lên server: chưa xoá"; n = queued), true);
            return;
        }
        self.store.set_pinned(&s.base_url, s.project, false);
        self.store.remove_project(&s.base_url, Some(s.project));
        self.cache_queue.clear();
        self.notify(tr("Đã xoá bản trong máy của dự án"), false);
    }

    /// Được ghi file trên NAS (import, xoá, khôi phục bản cũ).
    pub(crate) fn can_write_remote(&self) -> bool {
        let upload = self.server.info.as_ref().is_none_or(|i| i.upload_enabled);
        upload && self.server.can_edit()
    }

    /// So sánh bản cũ `v` của file đang mở lịch sử với bản hiện tại: tải bản cũ vào cảnh
    /// (như một file trong máy), nạp bản hiện tại nếu chưa nạp, rồi mở So sánh khi cả hai sẵn sàng.
    pub(crate) fn compare_version(&mut self, v: api_types::FileVersion) {
        let Some(h) = &self.history else { return };
        let Some(f) = self.dir.file(h.file_id) else { return };
        let name = crate::history::version_name(&f.name, &v);
        let (cur, folder, loaded) = (f.id, f.folder, f.part.is_some());
        if !loaded {
            self.dir_actions.push(crate::directory::DirAction::Reload(cur));
        }
        if let Some(old) = self.dir.files.iter().find(|o| o.name == name && o.remote.is_none()) {
            // Bản cũ đã có trong danh sách: chỉ cần nạp lại nếu đã unload.
            if old.part.is_none() {
                self.dir_actions.push(crate::directory::DirAction::Reload(old.id));
            }
        } else {
            let (settings, path) = self.server.settings.for_remote(&h.key);
            self.io.download_version(&settings, path, &v.id, name.clone(), folder);
        }
        self.notify(tr("Đang tải bản cũ để so sánh…"), false);
        self.pending_compare = Some((name, cur));
    }

    pub(super) fn finish_version_compare(&mut self) {
        let Some((name, cur)) = &self.pending_compare else { return };
        if self.loading.is_some() || !self.load_queue.is_empty() || !self.dir_actions.is_empty() {
            return;
        }
        let old = self.dir.files.iter().find(|f| &f.name == name && f.remote.is_none() && f.part.is_some()).map(|f| f.id);
        let cur_ready = self.dir.file(*cur).is_some_and(|f| f.part.is_some());
        if let (Some(old), true) = (old, cur_ready) {
            let cur = *cur;
            self.pending_compare = None;
            self.start_compare(old, cur);
        }
    }

    /// Các file của phiên trước đã nạp xong: đặt lại góc camera đã nhớ.
    pub(super) fn finish_restore(&mut self) {
        let Some((session, true)) = &self.restoring else { return };
        if self.loading.is_some() || !self.load_queue.is_empty() || self.pending_fit || self.server.busy || self.downloads > 0 || !self.dir_actions.is_empty() {
            return;
        }
        // Mọi file đã nạp xong (file nào lỗi thì bỏ qua): đặt camera nếu đã có mô hình.
        if let (Some(c), true) = (&session.camera, self.scene.is_some()) {
            c.apply(&mut self.camera);
        }
        // Màu riêng của cấu kiện (đặt bằng "Màu và trong suốt"): khi đủ các file lúc ghi. File có
        // thể về theo thứ tự khác (hình dựng sẵn về nhanh hơn): đổi chỉ số theo từng file.
        if let Some((key, paint)) = &session.paint {
            let now: Option<Vec<_>> = crate::views::key_files(key)
                .iter()
                .map(|k| self.dir.loaded().find(|f| crate::views::file_key(&f.name, f.size) == *k).and_then(|f| f.part.as_ref()).map(|p| p.elements.clone()))
                .collect();
            if let (Some(now), Some(scene)) = (now, self.scene.as_mut()) {
                paint.apply(scene, &|i| crate::views::remap_index(i, &now));
            }
        }
        // Con mắt: file nào đang tắt lúc ghi thì tắt lại.
        let off = session.off_files.clone();
        self.restoring = None;
        if !off.is_empty() {
            self.dir.apply_off_files(&off);
            if let Some(scene) = &mut self.scene {
                scene.hidden_ranges = self.dir.hidden_ranges();
                scene.touch();
            }
        }
    }
}
