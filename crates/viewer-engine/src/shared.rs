//! Dùng chung trong dự án: ghi chú, view đã lưu và cây thư mục Directory nằm trên server,
//! cả nhóm thấy như nhau.
//!
//! Khi đang mở một dự án (chế độ tài khoản), kho ghi chú / view trong trình duyệt được cất
//! sang một bên và thay bằng bản tải từ server; mỗi thay đổi gửi ngay lên server. Rời dự án
//! thì kho của trình duyệt quay lại. Danh sách được tải lại mỗi 30 giây để thấy thay đổi
//! của người khác.

use std::collections::{BTreeMap, HashMap, HashSet};

use api_types::{ProjectLayout, Role, SharedItem, SharedItems, ITEM_NOTE, ITEM_VIEW};

use crate::app::ViewerApp;
use crate::i18n::tr;
use crate::directory::Layout;
use crate::notes::{Note, NoteStore};
use crate::views::{SavedView, ViewStore};

/// Khoảng thời gian tải lại danh sách (giây).
const REFRESH: f64 = 30.0;

#[derive(Default)]
pub struct SharedSync {
    /// Dự án đang đồng bộ (0: không có, dùng kho của trình duyệt).
    pub project: i64,
    local_notes: Option<NoteStore>,
    local_views: Option<ViewStore>,
    next_fetch: f64,
    /// Đã nhận cây thư mục từ server (trước đó không gửi đè lên).
    layout_loaded: bool,
    layout_updated: i64,
    /// Bản cây thư mục đã gửi / nhận gần nhất (JSON đã chuẩn hoá).
    layout_sent: Option<String>,
    next_layout_push: f64,
    /// Mục đang chờ server trả lời sau khi sửa (giữ bản trong máy khi tải lại).
    pending: HashSet<i64>,
    /// Đã gửi hàng chờ thay đổi lúc offline (bản desktop) từ lần kết nối này.
    flushed: bool,
    /// View đang chờ server tạo (uid trong máy) → có thay đổi mới trong lúc chờ (gửi lại sau khi
    /// server trả id). Tránh gửi lệnh tạo thứ hai (trước đây: lưu view rồi ảnh chụp xong ngay
    /// sau đó tạo ra hai view trùng nhau).
    creating: HashMap<u64, bool>,
}

impl SharedSync {
    pub fn active(&self) -> bool {
        self.project != 0
    }

    /// Kho ghi chú của trình duyệt (để lưu), dù đang ở dự án hay không.
    pub fn local_notes<'a>(&'a self, live: &'a NoteStore) -> &'a NoteStore {
        self.local_notes.as_ref().unwrap_or(live)
    }

    pub fn local_views<'a>(&'a self, live: &'a ViewStore) -> &'a ViewStore {
        self.local_views.as_ref().unwrap_or(live)
    }
}

/// Phần dữ liệu ghi chú gửi lên server (bỏ các trường server tự quản).
fn note_data(n: &Note) -> serde_json::Value {
    let mut v = serde_json::to_value(n).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        for k in ["id", "server_id", "author", "author_id", "created", "replies"] {
            o.remove(k);
        }
    }
    v
}

/// Chỉ số các view trùng hệt một view khác trong `list` (cùng tên, góc nhìn, mặt cắt, ẩn/hiện…;
/// ảnh không tính). Giữ bản có ảnh (hoặc bản đầu tiên), trả về các bản còn lại, tăng dần.
fn duplicate_views(list: &[SavedView]) -> Vec<usize> {
    let key = |v: &SavedView| {
        let mut d = view_data(v);
        if let Some(o) = d.as_object_mut() {
            o.remove("image");
        }
        d.to_string()
    };
    let keys: Vec<String> = list.iter().map(key).collect();
    let mut out = Vec::new();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for (i, k) in keys.iter().enumerate() {
        match seen.get(k.as_str()).copied() {
            None => {
                seen.insert(k, i);
            }
            Some(j) => {
                // Bản đang giữ chưa có ảnh mà bản này có: giữ bản này.
                if list[j].image.is_none() && list[i].image.is_some() {
                    out.push(j);
                    seen.insert(k, i);
                } else {
                    out.push(i);
                }
            }
        }
    }
    out.sort_unstable();
    out
}

fn view_data(v: &SavedView) -> serde_json::Value {
    let mut d = serde_json::to_value(v).unwrap_or_default();
    if let Some(o) = d.as_object_mut() {
        for k in ["uid", "server_id", "author", "author_id"] {
            o.remove(k);
        }
    }
    d
}

/// Cây thư mục để so sánh / gửi: bỏ trạng thái bật/tắt (riêng từng người).
fn normalized(l: &Layout) -> (serde_json::Value, String) {
    let mut l = l.clone();
    for f in &mut l.folders {
        f.visible = true;
    }
    let v = serde_json::to_value(&l).unwrap_or_default();
    let s = v.to_string();
    (v, s)
}

impl ViewerApp {
    /// Quyền của người đang đăng nhập trong dự án đang đồng bộ.
    pub(crate) fn shared_role(&self) -> Option<Role> {
        let p = self.shared.project;
        self.server.projects.iter().find(|x| x.id == p).map(|x| x.role)
    }

    /// Có được sửa / xoá mục của `author_id` không (người tạo hoặc người Sửa trở lên).
    pub(crate) fn can_edit_shared(&self, author_id: Option<i64>) -> bool {
        if !self.shared.active() {
            return true;
        }
        let me = self.server.me.as_ref().map(|m| m.user.id);
        author_id.is_none() || author_id == me || self.shared_role().is_some_and(|r| r >= Role::Editor)
    }

    /// Gọi mỗi khung hình: đổi dự án, tải lại định kỳ, gửi cây thư mục khi đổi.
    pub(crate) fn shared_tick(&mut self, ctx: &egui::Context) {
        let s = &self.server;
        let want = if s.settings.accounts && s.in_project && s.me.is_some() { s.settings.project } else { 0 };
        if want != self.shared.project {
            self.switch_shared(want);
        }
        if want == 0 {
            return;
        }
        if self.server.offline {
            // Không gọi server: đã hiện bản trong máy; sửa cây thư mục thì xếp vào hàng chờ.
            self.shared.flushed = false;
            self.offline_layout_tick(want);
            return;
        }
        let now = ctx.input(|i| i.time);
        if !self.shared.flushed {
            self.shared.flushed = true;
            if self.flush_outbox(want) {
                // Đợi server nhận xong các thay đổi rồi mới tải lại danh sách.
                self.shared.next_fetch = now + 2.0;
            }
        }
        if now >= self.shared.next_fetch && self.note_drag.is_none() {
            self.shared.next_fetch = now + REFRESH;
            self.io.shared_items(&self.server.settings, want);
            self.io.get_layout(&self.server.settings, want);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(REFRESH));
        // Người Sửa trong dự án, hoặc được Sửa ít nhất một thư mục.
        let editor = self.shared_role().is_some_and(|r| r >= Role::Editor) || self.server.folder_roles.values().any(|r| *r >= Role::Editor);
        if editor && self.shared.layout_loaded && now >= self.shared.next_layout_push {
            self.shared.next_layout_push = now + 2.0;
            let (v, s) = normalized(&self.dir.layout());
            if self.shared.layout_sent.as_deref() != Some(s.as_str()) {
                self.shared.layout_sent = Some(s);
                self.io.put_layout(&self.server.settings, want, &v);
            }
        }
    }

    /// Đổi kho ghi chú / view giữa trình duyệt và dự án `want`.
    fn switch_shared(&mut self, want: i64) {
        if let Some(n) = self.shared.local_notes.take() {
            self.notes = n;
        }
        if let Some(v) = self.shared.local_views.take() {
            self.views = v;
        }
        self.shared = SharedSync { project: want, ..Default::default() };
        self.server.folder_roles.clear();
        if want != 0 && self.server.offline {
            self.shared.flushed = false;
        }
        if want != 0 {
            let visible = self.notes.visible;
            self.shared.local_notes = Some(std::mem::take(&mut self.notes));
            self.shared.local_views = Some(std::mem::take(&mut self.views));
            self.notes.visible = visible;
        }
        if want != 0 && self.server.offline {
            self.load_shared_cache(want);
        }
    }

    pub(crate) fn on_shared_items(&mut self, project: i64, r: Result<SharedItems, String>) {
        if project != self.shared.project {
            return;
        }
        let items = match r {
            Ok(l) => l.items,
            Err(e) => {
                self.server.status = trf!("Không tải được ghi chú / view: {e}"; e = e);
                return;
            }
        };
        // Giữ bản server trong máy (bản desktop) để xem khi offline.
        if self.store.enabled() {
            let base = self.server.settings.base_url.clone();
            let mut c = self.store.shared_cache(&base, project);
            c.items = items.clone();
            self.store.save_shared_cache(&base, project, &c);
        }
        self.apply_shared_items(items);
    }

    /// Thay ghi chú / view đang hiện bằng danh sách `items` (giữ trạng thái trong máy).
    fn apply_shared_items(&mut self, items: Vec<SharedItem>) {
        // Ghi chú: giữ id trong máy theo id server (để kéo nhãn không bị ngắt).
        let mut local_id: HashMap<i64, u64> = HashMap::new();
        let mut keep: HashMap<i64, Note> = HashMap::new();
        let mut unsynced: BTreeMap<String, Vec<Note>> = BTreeMap::new();
        for (k, list) in &self.notes.by_file {
            for n in list {
                match n.server_id {
                    Some(sid) => {
                        local_id.insert(sid, n.id);
                        if self.shared.pending.contains(&sid) {
                            keep.insert(sid, n.clone());
                        }
                    }
                    None => unsynced.entry(k.clone()).or_default().push(n.clone()),
                }
            }
        }
        let mut notes: BTreeMap<String, Vec<Note>> = BTreeMap::new();
        let mut thumbs: HashMap<i64, SavedView> = HashMap::new();
        for list in self.views.by_file.values() {
            for v in list {
                if let Some(sid) = v.server_id {
                    thumbs.insert(sid, v.clone());
                }
            }
        }
        let mut views: HashMap<String, Vec<SavedView>> = HashMap::new();
        for it in items {
            match it.kind.as_str() {
                ITEM_NOTE => {
                    let n = match keep.remove(&it.id) {
                        Some(n) => n,
                        None => {
                            let Ok(mut n) = serde_json::from_value::<Note>(it.data.clone()) else { continue };
                            n.id = local_id.get(&it.id).copied().unwrap_or_else(|| self.notes.alloc_id());
                            fill_note(&mut n, &it);
                            n
                        }
                    };
                    notes.entry(it.scope.clone()).or_default().push(n);
                }
                ITEM_VIEW => {
                    let Ok(mut v) = serde_json::from_value::<SavedView>(it.data.clone()) else { continue };
                    let old = thumbs.remove(&it.id);
                    v.uid = old.as_ref().map(|o| o.uid).unwrap_or_else(crate::views::next_uid);
                    v.server_id = Some(it.id);
                    v.author = Some(it.author.clone()).filter(|a| !a.is_empty());
                    v.author_id = Some(it.author_id);
                    // Ảnh lưu kèm view: server chưa có (máy này vừa chụp, chưa gửi xong, hoặc không
                    // được sửa view của người khác) thì giữ ảnh trong máy.
                    if v.image.is_none() {
                        v.image = old.as_ref().and_then(|o| o.image.clone());
                    }
                    // Ảnh thu nhỏ: giữ nếu view không đổi; ngược lại vẽ lại.
                    if let Some(o) = old.filter(|o| view_data(o) == view_data(&v)) {
                        v.thumb = o.thumb;
                        v.thumb_failed = o.thumb_failed;
                    }
                    views.entry(it.scope.clone()).or_default().push(v);
                }
                _ => {}
            }
        }
        for (k, list) in unsynced {
            notes.entry(k).or_default().extend(list);
        }
        // View trùng hệt nhau (do lỗi gửi tạo hai lần ở bản trước): giữ một, xoá bản thừa trên
        // server nếu được sửa.
        let mut extra = Vec::new();
        for list in views.values_mut() {
            for i in duplicate_views(list).into_iter().rev() {
                let v = list.remove(i);
                if self.can_edit_shared(v.author_id) {
                    extra.push(v.server_id);
                }
            }
        }
        views.retain(|_, l| !l.is_empty());
        self.notes.by_file = notes;
        self.views.by_file = views;
        if !self.server.is_guest() {
            for sid in extra {
                self.push_delete(sid);
            }
        }
    }

    pub(crate) fn on_shared_created(&mut self, project: i64, local: u64, r: Result<SharedItem, String>) {
        if project != self.shared.project {
            return;
        }
        let again = self.shared.creating.remove(&local).unwrap_or(false);
        let it = match r {
            Ok(it) => it,
            Err(e) => return self.notify(trf!("Không lưu được lên server: {e}"; e = e), true),
        };
        match it.kind.as_str() {
            ITEM_NOTE => {
                if let Some(n) = self.notes.by_file.values_mut().flatten().find(|n| n.id == local) {
                    fill_note(n, &it);
                }
            }
            ITEM_VIEW => {
                if let Some(v) = self.views.by_file.values_mut().flatten().find(|v| v.uid == local) {
                    v.server_id = Some(it.id);
                    v.author = Some(it.author.clone()).filter(|a| !a.is_empty());
                    v.author_id = Some(it.author_id);
                }
                // Có thay đổi trong lúc chờ (ảnh vừa chụp xong…): gửi bản mới như một lần sửa.
                if again {
                    self.push_view(local);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn on_shared_updated(&mut self, project: i64, r: Result<SharedItem, String>) {
        if project != self.shared.project {
            return;
        }
        match r {
            Ok(it) => {
                self.shared.pending.remove(&it.id);
                if it.kind == ITEM_NOTE {
                    if let Some(n) = self.notes.by_file.values_mut().flatten().find(|n| n.server_id == Some(it.id)) {
                        // Server có thể đã giữ lại nội dung (người Xem chỉ đổi được trạng thái).
                        if let Ok(fresh) = serde_json::from_value::<Note>(it.data.clone()) {
                            n.text = fresh.text;
                            n.status = fresh.status;
                            n.offset = fresh.offset;
                        }
                        fill_note(n, &it);
                    }
                }
            }
            Err(e) => {
                self.shared.pending.clear();
                self.shared.next_fetch = 0.0;
                self.notify(trf!("Không lưu được lên server: {e}"; e = e), true);
            }
        }
    }

    pub(crate) fn on_shared_layout(&mut self, project: i64, r: Result<ProjectLayout, String>) {
        if project != self.shared.project {
            return;
        }
        let l = match r {
            Ok(l) => l,
            Err(e) => return self.notify(trf!("Cây thư mục dùng chung: {e}"; e = e), true),
        };
        if self.store.enabled() && !self.server.offline {
            let base = self.server.settings.base_url.clone();
            let mut c = self.store.shared_cache(&base, project);
            c.layout = Some(l.clone());
            self.store.save_shared_cache(&base, project, &c);
        }
        self.apply_shared_layout(l);
    }

    fn apply_shared_layout(&mut self, l: ProjectLayout) {
        self.shared.layout_loaded = true;
        self.server.folder_roles = l.roles.clone();
        if l.updated == self.shared.layout_updated && l.updated != 0 {
            return;
        }
        self.shared.layout_updated = l.updated;
        let Some(mut layout) = l.data.and_then(|d| serde_json::from_value::<Layout>(d).ok()) else {
            // Chưa ai lưu: người Sửa sẽ gửi cây thư mục đang có lên.
            self.shared.layout_sent = None;
            return;
        };
        let (_, s) = normalized(&layout);
        if self.shared.layout_sent.as_deref() == Some(s.as_str()) {
            return;
        }
        self.shared.layout_sent = Some(s);
        // Bật/tắt thư mục là của riêng từng người: giữ như đang có.
        let cur = self.dir.layout();
        for f in &mut layout.folders {
            if let Some(c) = cur.folders.iter().find(|c| c.id == f.id) {
                f.visible = c.visible;
            }
        }
        self.apply_layout(layout);
    }

    /// Gửi ghi chú `id` (tạo mới hoặc cập nhật).
    pub(crate) fn push_note(&mut self, id: u64) {
        if !self.shared.active() || self.server.is_guest() {
            return;
        }
        let Some((scope, n)) =
            self.notes.by_file.iter().find_map(|(k, l)| l.iter().find(|n| n.id == id).map(|n| (k.clone(), n.clone())))
        else {
            return;
        };
        let p = self.shared.project;
        if self.server.offline {
            let fake = self.queue_offline(n.server_id, ITEM_NOTE, &scope, note_data(&n));
            let me = self.server.me.as_ref().map(|m| (m.user.id, m.user.display_name.clone()));
            if let Some(n) = self.notes.by_file.values_mut().flatten().find(|n| n.id == id) {
                n.server_id = n.server_id.or(fake);
                if let (None, Some((mid, name))) = (n.author_id, me) {
                    n.author_id = Some(mid);
                    n.author = Some(name);
                }
            }
            return;
        }
        match n.server_id {
            Some(sid) => {
                self.shared.pending.insert(sid);
                self.io.update_item(&self.server.settings, p, sid, &note_data(&n));
            }
            None => self.io.create_item(&self.server.settings, p, ITEM_NOTE, &scope, note_data(&n), n.id),
        }
    }

    pub(crate) fn push_note_reply(&mut self, server_id: i64, text: String) {
        if self.server.is_guest() {
            return;
        }
        if self.shared.active() && self.server.offline {
            let (base, p) = (self.server.settings.base_url.clone(), self.shared.project);
            let mut ob = self.store.outbox(&base, p);
            if !ob.reply(server_id, &text) {
                return self.notify(tr("Ghi chú này chưa được gửi lên server: trả lời sau khi có mạng"), true);
            }
            self.store.save_outbox(&base, p, &ob);
            let author = self.server.me.as_ref().map(|m| m.user.display_name.clone()).unwrap_or_default();
            let time = unix_now();
            if let Some(n) = self.notes.by_file.values_mut().flatten().find(|n| n.server_id == Some(server_id)) {
                n.replies.push(api_types::NoteReply { author, time, text });
            }
            return;
        }
        if self.shared.active() {
            self.io.reply_item(&self.server.settings, self.shared.project, server_id, &text);
        }
    }

    /// Gửi view có `uid` (tạo mới hoặc cập nhật).
    pub(crate) fn push_view(&mut self, uid: u64) {
        if !self.shared.active() || self.server.is_guest() {
            return;
        }
        let Some((scope, v)) =
            self.views.by_file.iter().find_map(|(k, l)| l.iter().find(|v| v.uid == uid).map(|v| (k.clone(), v.clone())))
        else {
            return;
        };
        let p = self.shared.project;
        if self.server.offline {
            let fake = self.queue_offline(v.server_id, ITEM_VIEW, &scope, view_data(&v));
            let me = self.server.me.as_ref().map(|m| (m.user.id, m.user.display_name.clone()));
            if let Some(v) = self.views.by_file.values_mut().flatten().find(|v| v.uid == uid) {
                v.server_id = v.server_id.or(fake);
                if let (None, Some((mid, name))) = (v.author_id, me) {
                    v.author_id = Some(mid);
                    v.author = Some(name);
                }
            }
            return;
        }
        match v.server_id {
            Some(sid) => {
                self.shared.pending.insert(sid);
                self.io.update_item(&self.server.settings, p, sid, &view_data(&v));
            }
            None => {
                if let Some(again) = self.shared.creating.get_mut(&uid) {
                    *again = true;
                    return;
                }
                self.shared.creating.insert(uid, false);
                self.io.create_item(&self.server.settings, p, ITEM_VIEW, &scope, view_data(&v), v.uid)
            }
        }
    }

    /// Xoá trên server (ghi chú hoặc view đã đồng bộ).
    pub(crate) fn push_delete(&mut self, server_id: Option<i64>) {
        if let (true, Some(sid)) = (self.shared.active() && !self.server.is_guest(), server_id) {
            if self.server.offline {
                let (base, p) = (self.server.settings.base_url.clone(), self.shared.project);
                let mut ob = self.store.outbox(&base, p);
                ob.delete(sid);
                self.store.save_outbox(&base, p, &ob);
                return;
            }
            self.io.delete_item(&self.server.settings, self.shared.project, sid);
        }
    }
}

impl ViewerApp {
    /// Xếp một thay đổi lúc offline vào hàng chờ. Trả về id tạm khi là mục mới.
    fn queue_offline(&mut self, server_id: Option<i64>, kind: &str, scope: &str, data: serde_json::Value) -> Option<i64> {
        let (base, p) = (self.server.settings.base_url.clone(), self.shared.project);
        let mut ob = self.store.outbox(&base, p);
        let fake = match server_id {
            Some(sid) => {
                ob.update(sid, data);
                None
            }
            None => Some(ob.create(kind, scope, data)),
        };
        self.store.save_outbox(&base, p, &ob);
        fake
    }

    /// Offline: hiện ghi chú / view / cây thư mục của dự án từ bản trong máy, cộng các thay đổi
    /// đang chờ gửi.
    fn load_shared_cache(&mut self, project: i64) {
        let base = self.server.settings.base_url.clone();
        let cache = self.store.shared_cache(&base, project);
        let ob = self.store.outbox(&base, project);
        let mut items = cache.items;
        let (mid, name) = self.server.me.as_ref().map(|m| (m.user.id, m.user.display_name.clone())).unwrap_or_default();
        ob.apply(&mut items, (mid, &name), unix_now());
        self.apply_shared_items(items);
        let mut layout = cache.layout.unwrap_or_default();
        if let Some(d) = ob.layout {
            layout.data = Some(d);
        }
        self.apply_shared_layout(layout);
        self.shared.layout_loaded = true;
    }

    /// Offline: cây thư mục đổi thì giữ lại để gửi khi có mạng (người Sửa trở lên).
    fn offline_layout_tick(&mut self, project: i64) {
        let editor = self.shared_role().is_some_and(|r| r >= Role::Editor);
        if !editor || !self.shared.layout_loaded || !self.store.enabled() {
            return;
        }
        let (v, s) = normalized(&self.dir.layout());
        if self.shared.layout_sent.as_deref() == Some(s.as_str()) {
            return;
        }
        self.shared.layout_sent = Some(s);
        let base = self.server.settings.base_url.clone();
        let mut ob = self.store.outbox(&base, project);
        ob.layout = Some(v);
        self.store.save_outbox(&base, project, &ob);
    }

    /// Có mạng lại: gửi các thay đổi làm lúc offline. Trả về true khi có gửi.
    fn flush_outbox(&mut self, project: i64) -> bool {
        if !self.store.enabled() {
            return false;
        }
        let base = self.server.settings.base_url.clone();
        let ob = self.store.outbox(&base, project);
        if ob.is_empty() {
            return false;
        }
        let s = self.server.settings.clone();
        let mut n = 0;
        for op in &ob.ops {
            match op {
                crate::store::OutOp::Create { kind, scope, data, .. } => self.io.create_item(&s, project, kind, scope, data.clone(), 0),
                crate::store::OutOp::Update { id, data } => self.io.update_item(&s, project, *id, data),
                crate::store::OutOp::Delete { id } => self.io.delete_item(&s, project, *id),
                crate::store::OutOp::Reply { id, text } => self.io.reply_item(&s, project, *id, text),
            }
            n += 1;
        }
        if let Some(l) = &ob.layout {
            if self.shared_role().is_some_and(|r| r >= Role::Editor) {
                self.io.put_layout(&s, project, l);
                n += 1;
            }
        }
        self.store.save_outbox(&base, project, &Default::default());
        self.notify(trf!("Đã gửi lên server {n} thay đổi làm lúc offline (ghi chú, view, thư mục)"; n = n), false);
        true
    }

    /// Số thay đổi lúc offline của dự án đang mở còn chờ gửi.
    pub(crate) fn outbox_len(&self) -> usize {
        if !self.shared.active() {
            return 0;
        }
        let base = &self.server.settings.base_url;
        let ob = self.store.outbox(base, self.shared.project);
        ob.ops.len() + usize::from(ob.layout.is_some()) + self.store.erection_outbox(base, self.shared.project).len()
    }
}

fn unix_now() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }
    #[cfg(target_arch = "wasm32")]
    {
        (js_sys::Date::now() / 1000.0) as i64
    }
}

fn fill_note(n: &mut Note, it: &SharedItem) {
    n.server_id = Some(it.id);
    n.author = Some(it.author.clone()).filter(|a| !a.is_empty());
    n.author_id = Some(it.author_id);
    n.created = it.created;
    n.replies = it
        .data
        .get("replies")
        .and_then(|r| serde_json::from_value::<Vec<api_types::NoteReply>>(r.clone()).ok())
        .unwrap_or_default();
}

/// Ngày giờ dạng "25/12/2026 14:05" (giờ UTC+7, giờ Việt Nam).
pub fn format_time(unix: i64) -> String {
    if unix <= 0 {
        return String::new();
    }
    let t = unix + 7 * 3600;
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    // Đổi số ngày từ 1970-01-01 sang ngày/tháng/năm (thuật toán civil_from_days).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{d:02}/{m:02}/{y} {:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_and_view_data_roundtrip() {
        let n: Note = serde_json::from_value(serde_json::json!({"anchor":[1.0,2.0,3.0],"offset":[70.0,-60.0],"text":"A"})).unwrap();
        let back: Note = serde_json::from_value(note_data(&n)).expect("ghi chú đọc lại được từ dữ liệu server");
        assert_eq!(back.text, "A");
        assert_eq!(back.status, crate::notes::STATUS_OPEN);
        let v: SavedView = serde_json::from_value(serde_json::json!({
            "name":"V","camera":{"target":[0.0,0.0,0.0],"distance":5.0,"yaw":0.0,"pitch":0.0},"section":"Off",
            "hidden_types":[],"hidden_storeys":[],"hidden_elements":[],"isolated":null
        }))
        .unwrap();
        let back: SavedView = serde_json::from_value(view_data(&v)).expect("view đọc lại được từ dữ liệu server");
        assert_eq!(back.name, "V");
    }

    #[test]
    fn duplicate_views_keep_the_one_with_image() {
        let mk = |name: &str, image: Option<&str>| {
            let mut v: SavedView = serde_json::from_value(serde_json::json!({
                "name":name,"camera":{"target":[0.0,0.0,0.0],"distance":5.0,"yaw":0.0,"pitch":0.0},"section":"Off",
                "hidden_types":[],"hidden_storeys":[],"hidden_elements":[],"isolated":null
            }))
            .unwrap();
            v.image = image.map(str::to_string);
            v
        };
        // Lỗi cũ: cùng một view gửi tạo hai lần (bản đầu chưa có ảnh, bản sau có ảnh).
        let list = vec![mk("View 1", None), mk("View 1", Some("png")), mk("View 3", None)];
        assert_eq!(duplicate_views(&list), vec![0]);
        // Hai view khác tên không phải trùng.
        let list = vec![mk("View 1", None), mk("View 2", None)];
        assert!(duplicate_views(&list).is_empty());
    }

    #[test]
    fn time_format() {
        // 2026-12-25 07:00 UTC = 14:00 giờ Việt Nam
        assert_eq!(format_time(1_798_182_000), "25/12/2026 14:00");
        assert_eq!(format_time(0), "");
    }
}
