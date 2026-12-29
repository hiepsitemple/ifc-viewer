//! Ghi chú và trao đổi BCF; chọn ảnh dự án.

use super::*;

impl ViewerApp {
    /// Xoá ghi chú `id` (cả trên server nếu đang ở dự án). Người Xem chỉ xoá được ghi chú của mình.
    pub(crate) fn delete_note(&mut self, id: u64) {
        let author = self.notes.by_file.values().flatten().find(|n| n.id == id).map(|n| n.author_id);
        if author.is_some_and(|a| !self.can_edit_shared(a)) {
            return self.notify(tr("Chỉ người tạo ghi chú hoặc người Sửa mới xoá được"), true);
        }
        if let Some(n) = self.notes.take(id) {
            self.push_delete(n.server_id);
        }
    }

    /// Xuất ghi chú của tập file đang mở ra file BCF.
    pub(crate) fn export_bcf(&mut self) {
        let Some(scene) = &self.scene else { return };
        let key = self.file_key();
        let list = self.notes.list(&key).to_vec();
        if list.is_empty() {
            return;
        }
        let ifc = self.dir.files.first().map(|f| f.name.clone()).unwrap_or_else(|| "model.ifc".into());
        let dir = self.camera.target - self.camera.eye();
        match crate::bcf::export(&list, &ifc, scene.geometry.origin, dir, self.camera.fov_y.to_degrees(), crate::bcf::now()) {
            Ok(bytes) => {
                let stem = ifc.rsplit_once('.').map_or(ifc.as_str(), |(a, _)| a).to_owned();
                self.io.save_file(&format!("{stem}-notes.bcf"), bytes, "application/octet-stream");
                self.notify(trf!("Đã xuất {n} ghi chú ra BCF"; n = list.len()), false);
            }
            Err(e) => self.notify(trf!("Không xuất được BCF: {e}"; e = e), true),
        }
    }

    /// Chọn ảnh (PNG / JPEG) trên máy làm ảnh đại diện của dự án `project`.
    pub(crate) fn pick_project_image(&self, project: i64) {
        let slot = self.image_incoming.clone();
        self.io.pick_file(tr("Ảnh"), &["png", "jpg", "jpeg"], move |_, bytes| {
            if let Ok(mut g) = slot.lock() {
                *g = Some((project, bytes));
            }
        });
    }

    /// Chọn file BCF để nhập thành ghi chú.
    pub(crate) fn pick_bcf(&self) {
        let slot = self.bcf_incoming.clone();
        self.io.pick_file("BCF", &["bcf", "bcfzip"], move |name, bytes| {
            if let Ok(mut g) = slot.lock() {
                *g = Some((name, bytes));
            }
        });
    }

    /// Nhập các topic của file BCF thành ghi chú (chỉ vào cấu kiện theo GlobalId; không có
    /// cấu kiện thì đặt ở điểm camera của topic nhìn tới).
    pub(super) fn import_bcf(&mut self, name: &str, bytes: &[u8]) {
        let Some(scene) = &self.scene else { return };
        let topics = match crate::bcf::import(bytes) {
            Ok(t) => t,
            Err(e) => return self.notify(trf!("Không đọc được {name}: {e}"; name = name, e = crate::i18n::tr_dyn(&e)), true),
        };
        let by_guid: rustc_hash::FxHashMap<&str, ifc_core::ElementIndex> =
            scene.model.elements.iter().enumerate().map(|(i, e)| (e.global_id.as_str(), i as ifc_core::ElementIndex)).collect();
        let o = scene.geometry.origin;
        let o = Vec3::new(o[0] as f32, o[1] as f32, o[2] as f32);
        let mut notes = Vec::new();
        let mut matched = 0;
        for t in &topics {
            let hit = t.guids.iter().find_map(|g| by_guid.get(g.as_str()).copied()).filter(|&e| scene.bounds_of(e).is_valid());
            let (anchor, gid, label) = match hit {
                Some(e) => {
                    matched += 1;
                    let b = scene.bounds_of(e);
                    let c = b.center();
                    let el = scene.model.element(e);
                    (Vec3::new(c[0], c[1], b.max[2]), Some(el.global_id.clone()), Some(el.label()))
                }
                None => match &t.camera {
                    Some(c) => (c.eye - o + c.dir.normalize_or_zero() * 10.0, None, None),
                    None => (self.camera.target, None, None),
                },
            };
            notes.push(crate::bcf::to_note(t, anchor, gid, label));
        }
        let key = self.file_key();
        self.notes.visible = true;
        for n in notes {
            let id = self.notes.add(&key, n);
            self.push_note(id);
        }
        self.notify(trf!("Đã nhập {n} ghi chú từ BCF ({m} chỉ được vào cấu kiện)"; n = topics.len(), m = matched), false);
    }
}
