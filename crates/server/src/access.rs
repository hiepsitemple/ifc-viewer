//! Quyền theo thư mục của Directory.
//!
//! Cây thư mục nằm trong layout dùng chung của dự án (JSON do viewer ghi):
//! `{"folders": [{"id", "parent", ...}], "files": {"<dự án>:<đường dẫn>": {"folder", ...}}}`.
//! Quản lý dự án đặt quyền riêng cho từng người / nhóm trên một thư mục (`0` = thư mục gốc);
//! thư mục không đặt riêng thì kế thừa thư mục cha, tới gốc thì dùng quyền trong dự án.
//! Quản lý dự án luôn thấy và sửa được mọi thư mục.

use std::collections::{BTreeMap, HashMap, HashSet};

use api_types::{FolderRole, Role, ROOT_FOLDER};
use serde_json::{Map, Value};

/// Giới hạn độ sâu khi đi lên cây (chống vòng lặp trong layout hỏng).
const MAX_DEPTH: usize = 64;

/// Cây thư mục rút từ layout.
#[derive(Debug, Default, Clone)]
pub struct Tree {
    /// Thư mục → thư mục cha (`None`: nằm ở gốc).
    parent: HashMap<u64, Option<u64>>,
    /// Đường dẫn file trong dự án → thư mục.
    files: HashMap<String, u64>,
}

fn folder_id(v: &Value) -> Option<u64> {
    v.get("id").and_then(Value::as_u64)
}

fn parent_of(v: &Value) -> Option<u64> {
    v.get("parent").and_then(Value::as_u64)
}

/// Khoá file trong layout (`"<dự án>:<đường dẫn>"`) → đường dẫn.
fn key_path(project: i64, key: &str) -> &str {
    let prefix = format!("{project}:");
    key.strip_prefix(prefix.as_str()).unwrap_or(key).trim_start_matches('/')
}

impl Tree {
    pub fn parse(project: i64, layout: Option<&Value>) -> Tree {
        let mut t = Tree::default();
        let Some(l) = layout else { return t };
        for f in l.get("folders").and_then(Value::as_array).into_iter().flatten() {
            if let Some(id) = folder_id(f).filter(|id| *id != ROOT_FOLDER) {
                t.parent.insert(id, parent_of(f));
            }
        }
        for (k, m) in l.get("files").and_then(Value::as_object).into_iter().flatten() {
            if let Some(f) = m.get("folder").and_then(Value::as_u64) {
                t.files.insert(key_path(project, k).to_owned(), f);
            }
        }
        t
    }

    fn exists(&self, f: u64) -> bool {
        f == ROOT_FOLDER || self.parent.contains_key(&f)
    }

    /// Thư mục chứa file `path` (gốc nếu không xếp vào thư mục nào).
    pub fn folder_of(&self, path: &str) -> u64 {
        self.files.get(path.trim_start_matches('/')).copied().filter(|f| self.exists(*f)).unwrap_or(ROOT_FOLDER)
    }

    /// Thư mục cha (gốc nếu không có hoặc không còn).
    fn up(&self, f: u64) -> u64 {
        self.parent.get(&f).copied().flatten().filter(|p| self.exists(*p) && *p != f).unwrap_or(ROOT_FOLDER)
    }

    pub fn folders(&self) -> impl Iterator<Item = u64> + '_ {
        self.parent.keys().copied()
    }
}

/// Quyền thực tế của một người trong một dự án, theo thư mục.
#[derive(Debug, Clone)]
pub struct Access {
    /// Quyền trong dự án (đã tính giới hạn gói Free).
    pub base: Role,
    pub tree: Tree,
    grants: HashMap<u64, FolderRole>,
    /// Gói Free ngoài các dự án đủ tính năng: tối đa Xem.
    limited: bool,
}

impl Access {
    pub fn new(base: Role, tree: Tree, grants: HashMap<u64, FolderRole>, limited: bool) -> Self {
        Self { base, tree, grants, limited }
    }

    /// Quản lý dự án: thấy và sửa mọi thứ, layout không cần lọc.
    pub fn is_manager(&self) -> bool {
        self.base == Role::Manager
    }

    /// Có quyền thư mục nào khác quyền trong dự án (phải lọc file, ghi chú…).
    pub fn restricted(&self) -> bool {
        !self.is_manager() && !self.grants.is_empty()
    }

    /// Quyền trên thư mục `f` (`None`: không được thấy).
    pub fn folder_role(&self, f: u64) -> Option<Role> {
        if self.is_manager() {
            return Some(Role::Manager);
        }
        let mut cur = f;
        let mut found = None;
        for _ in 0..MAX_DEPTH {
            if let Some(g) = self.grants.get(&cur) {
                found = Some(*g);
                break;
            }
            if cur == ROOT_FOLDER {
                break;
            }
            cur = self.tree.up(cur);
        }
        let role = match found {
            None => Some(self.base),
            Some(FolderRole::None) => None,
            Some(FolderRole::Viewer) => Some(Role::Viewer),
            Some(FolderRole::Editor) => Some(Role::Editor),
        };
        role.map(|r| if self.limited { r.min(Role::Viewer) } else { r })
    }

    /// Quyền trên file `path`.
    pub fn file_role(&self, path: &str) -> Option<Role> {
        self.folder_role(self.tree.folder_of(path))
    }

    pub fn can_edit_folder(&self, f: u64) -> bool {
        self.folder_role(f).is_some_and(|r| r >= Role::Editor)
    }

    /// Được sửa ít nhất một thư mục (để biết có được gửi layout lên không).
    pub fn edits_somewhere(&self) -> bool {
        self.can_edit_folder(ROOT_FOLDER) || self.tree.folders().any(|f| self.can_edit_folder(f))
    }

    /// Quyền trên từng thư mục thấy được (gồm gốc), gửi cho viewer.
    pub fn roles(&self) -> BTreeMap<u64, Role> {
        std::iter::once(ROOT_FOLDER)
            .chain(self.tree.folders())
            .filter_map(|f| self.folder_role(f).map(|r| (f, r)))
            .collect()
    }

    /// Thư mục thấy được gần nhất từ `f` trở lên (`None`: gốc).
    fn visible_ancestor(&self, f: Option<u64>) -> Option<u64> {
        let mut cur = f?;
        for _ in 0..MAX_DEPTH {
            if cur == ROOT_FOLDER || !self.tree.exists(cur) {
                return None;
            }
            if self.folder_role(cur).is_some() {
                return Some(cur);
            }
            cur = self.tree.up(cur);
        }
        None
    }

    /// Layout chỉ gồm thư mục và file người này thấy được. Thư mục có cha bị ẩn thì treo
    /// vào thư mục thấy được gần nhất.
    pub fn filter_layout(&self, project: i64, layout: &Value) -> Value {
        if self.is_manager() {
            return layout.clone();
        }
        let mut out = layout.clone();
        if let Some(folders) = out.get_mut("folders").and_then(Value::as_array_mut) {
            folders.retain(|f| folder_id(f).is_some_and(|id| self.folder_role(id).is_some()));
            for f in folders.iter_mut() {
                let p = self.visible_ancestor(parent_of(f));
                if p != parent_of(f) {
                    if let Some(obj) = f.as_object_mut() {
                        obj.insert("parent".into(), p.map_or(Value::Null, Value::from));
                    }
                }
            }
        }
        if let Some(files) = out.get_mut("files").and_then(Value::as_object_mut) {
            files.retain(|k, _| self.file_role(key_path(project, k)).is_some());
            for (_, m) in files.iter_mut() {
                let f = m.get("folder").and_then(Value::as_u64);
                let p = self.visible_ancestor(f);
                if p != f {
                    if let Some(obj) = m.as_object_mut() {
                        obj.insert("folder".into(), p.map_or(Value::Null, Value::from));
                    }
                }
            }
        }
        out
    }

    /// Ghép layout người này gửi (`incoming`) vào layout đang lưu (`stored`): chỉ nhận thay
    /// đổi ở những chỗ họ được sửa, phần còn lại (kể cả phần bị ẩn) giữ nguyên.
    pub fn merge_layout(&self, project: i64, stored: &Value, incoming: &Value) -> Value {
        if self.is_manager() {
            // Giữ vị trí các file máy này chưa biết (vừa được người khác thêm vào thư mục).
            let mut out = incoming.clone();
            if let (Some(s_files), Some(o)) = (stored.get("files").and_then(Value::as_object), out.as_object_mut()) {
                let files = o.entry("files").or_insert_with(|| Value::Object(Map::new()));
                if let Some(files) = files.as_object_mut() {
                    for (k, v) in s_files {
                        files.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
            }
            return out;
        }
        let folders_of = |v: &Value| -> Vec<Value> { v.get("folders").and_then(Value::as_array).cloned().unwrap_or_default() };
        let s_folders = folders_of(stored);
        let i_folders = folders_of(incoming);
        let s_ids: HashSet<u64> = s_folders.iter().filter_map(folder_id).collect();
        let i_map: HashMap<u64, &Value> = i_folders.iter().filter_map(|f| folder_id(f).map(|id| (id, f))).collect();
        let i_parent: HashMap<u64, Option<u64>> = i_folders.iter().filter_map(|f| folder_id(f).map(|id| (id, parent_of(f)))).collect();

        // Thư mục mới (chưa có trên server): được thêm nếu sửa được thư mục cũ gần nhất phía trên.
        let anchor_editable = |start: Option<u64>| -> bool {
            let mut cur = start;
            for _ in 0..MAX_DEPTH {
                match cur {
                    None => return self.can_edit_folder(ROOT_FOLDER),
                    Some(f) if s_ids.contains(&f) => return self.can_edit_folder(f),
                    Some(f) => cur = i_parent.get(&f).copied().flatten(),
                }
            }
            false
        };
        let dest_ok = |p: Option<u64>| -> bool {
            match p {
                None => self.can_edit_folder(ROOT_FOLDER),
                Some(f) if s_ids.contains(&f) => self.can_edit_folder(f),
                Some(f) => i_map.contains_key(&f) && anchor_editable(Some(f)),
            }
        };

        let mut folders: Vec<Value> = Vec::new();
        for sf in &s_folders {
            let Some(id) = folder_id(sf) else { continue };
            if !self.can_edit_folder(id) {
                folders.push(sf.clone());
                continue;
            }
            let old_parent = parent_of(sf);
            let parent_ok = |p: Option<u64>| p.map_or(self.can_edit_folder(ROOT_FOLDER), |p| self.can_edit_folder(p));
            match i_map.get(&id) {
                // Xoá thư mục: cần quyền Sửa trên cả thư mục cha.
                None => {
                    if !parent_ok(old_parent) {
                        folders.push(sf.clone());
                    }
                }
                Some(nf) => {
                    let mut nf = (*nf).clone();
                    let new_parent = parent_of(&nf);
                    if new_parent != old_parent && !(parent_ok(old_parent) && dest_ok(new_parent)) {
                        if let Some(obj) = nf.as_object_mut() {
                            obj.insert("parent".into(), old_parent.map_or(Value::Null, Value::from));
                        }
                    }
                    folders.push(nf);
                }
            }
        }
        let kept: HashSet<u64> = folders.iter().filter_map(folder_id).collect();
        for nf in &i_folders {
            let Some(id) = folder_id(nf) else { continue };
            if !s_ids.contains(&id) && !kept.contains(&id) && anchor_editable(parent_of(nf)) {
                folders.push(nf.clone());
            }
        }
        let all: HashSet<u64> = folders.iter().filter_map(folder_id).collect();

        // File: chỉ chuyển được giữa hai thư mục mình được sửa.
        let files_of = |v: &Value| -> Map<String, Value> { v.get("files").and_then(Value::as_object).cloned().unwrap_or_default() };
        let s_files = files_of(stored);
        let i_files = files_of(incoming);
        let mut files = Map::new();
        let keys: Vec<&String> = s_files.keys().chain(i_files.keys().filter(|k| !s_files.contains_key(*k))).collect();
        for k in keys {
            let s = s_files.get(k);
            let old_folder = s.and_then(|m| m.get("folder")).and_then(Value::as_u64);
            let old = old_folder.filter(|f| s_ids.contains(f)).unwrap_or(ROOT_FOLDER);
            if !self.can_edit_folder(old) || self.file_role(key_path(project, k)).is_none() {
                if let Some(s) = s {
                    files.insert(k.clone(), s.clone());
                }
                continue;
            }
            match i_files.get(k) {
                // Không có trong bản gửi lên (máy chưa biết file mới thêm): giữ nguyên.
                None => {
                    if let Some(s) = s {
                        files.insert(k.clone(), s.clone());
                    }
                }
                Some(m) => {
                    let mut m = m.clone();
                    let new_folder = m.get("folder").and_then(Value::as_u64);
                    let moved = new_folder != old_folder;
                    let ok = !moved || new_folder.map_or(self.can_edit_folder(ROOT_FOLDER), |f| all.contains(&f) && dest_ok(Some(f)));
                    if !ok {
                        if let Some(obj) = m.as_object_mut() {
                            obj.insert("folder".into(), old_folder.map_or(Value::Null, Value::from));
                        }
                    }
                    files.insert(k.clone(), m);
                }
            }
        }
        let mut out = incoming.as_object().cloned().unwrap_or_default();
        out.insert("folders".into(), Value::Array(folders));
        out.insert("files".into(), Value::Object(files));
        Value::Object(out)
    }
}

/// Đặt file `path` vào thư mục `folder` trong layout (thêm khi tải file mới vào thư mục).
pub fn place_file(project: i64, layout: Option<Value>, path: &str, folder: u64) -> Value {
    let mut l = layout.filter(Value::is_object).unwrap_or_else(|| serde_json::json!({"folders": [], "files": {}}));
    let key = format!("{project}:{}", path.trim_start_matches('/'));
    let obj = l.as_object_mut().expect("layout là object");
    let files = obj.entry("files").or_insert_with(|| Value::Object(Map::new()));
    if !files.is_object() {
        *files = Value::Object(Map::new());
    }
    let files = files.as_object_mut().expect("files là object");
    let entry = files.entry(key).or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    let folder = if folder == ROOT_FOLDER { Value::Null } else { Value::from(folder) };
    entry.as_object_mut().expect("mục file là object").insert("folder".into(), folder);
    l
}

/// Tên file trong khoá phạm vi của ghi chú / view (`"tên#cỡ|tên#cỡ"`).
pub fn scope_names(scope: &str) -> impl Iterator<Item = &str> {
    scope.split('|').filter(|s| !s.is_empty()).map(|part| part.rsplit_once('#').map_or(part, |(n, _)| n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn layout() -> Value {
        json!({
            "folders": [
                {"id": 1, "name": "ARC", "parent": null},
                {"id": 2, "name": "STR", "parent": null},
                {"id": 3, "name": "Tracage", "parent": 2}
            ],
            "files": {
                "7:arc.ifc": {"folder": 1},
                "7:str.ifc": {"folder": 2},
                "7:tr.ifc": {"folder": 3},
                "7:goc.ifc": {"folder": null}
            }
        })
    }

    fn access(base: Role, grants: &[(u64, FolderRole)], limited: bool) -> Access {
        let l = layout();
        Access::new(base, Tree::parse(7, Some(&l)), grants.iter().copied().collect(), limited)
    }

    #[test]
    fn inherits_from_parent_and_root() {
        // Thầu phụ kết cấu: không thấy gì ở gốc, được sửa STR (và thư mục con).
        let a = access(Role::Viewer, &[(ROOT_FOLDER, FolderRole::None), (2, FolderRole::Editor)], false);
        assert_eq!(a.file_role("arc.ifc"), None);
        assert_eq!(a.file_role("goc.ifc"), None);
        assert_eq!(a.file_role("str.ifc"), Some(Role::Editor));
        assert_eq!(a.file_role("tr.ifc"), Some(Role::Editor));
        assert_eq!(a.file_role("moi.ifc"), None, "file chưa xếp thư mục nằm ở gốc");
        // Gói Free ngoài 5 dự án: tối đa Xem.
        let a = access(Role::Viewer, &[(2, FolderRole::Editor)], true);
        assert_eq!(a.file_role("str.ifc"), Some(Role::Viewer));
        // Quản lý dự án luôn thấy hết.
        let a = access(Role::Manager, &[(ROOT_FOLDER, FolderRole::None)], false);
        assert_eq!(a.file_role("arc.ifc"), Some(Role::Manager));
    }

    #[test]
    fn filter_hides_folders_and_files() {
        let a = access(Role::Editor, &[(2, FolderRole::None), (3, FolderRole::Viewer)], false);
        let f = a.filter_layout(7, &layout());
        let ids: Vec<u64> = f["folders"].as_array().unwrap().iter().filter_map(folder_id).collect();
        assert_eq!(ids, vec![1, 3]);
        // Tracage nằm trong STR (ẩn) → treo ở gốc.
        assert_eq!(f["folders"][1]["parent"], Value::Null);
        let files = f["files"].as_object().unwrap();
        assert!(files.contains_key("7:arc.ifc") && files.contains_key("7:tr.ifc") && !files.contains_key("7:str.ifc"));
        let roles = a.roles();
        assert_eq!(roles.get(&3), Some(&Role::Viewer));
        assert_eq!(roles.get(&2), None);
        assert_eq!(roles.get(&ROOT_FOLDER), Some(&Role::Editor));
    }

    #[test]
    fn merge_keeps_what_user_cannot_change() {
        // Người Sửa nhưng STR bị ẩn, Tracage chỉ xem.
        let a = access(Role::Editor, &[(2, FolderRole::None), (3, FolderRole::Viewer)], false);
        let stored = layout();
        let mut incoming = a.filter_layout(7, &stored);
        // Họ đổi tên ARC, thêm thư mục MEP, chuyển arc.ifc vào MEP, thử chuyển tr.ifc ra gốc,
        // thử xoá Tracage.
        incoming["folders"][0]["name"] = json!("ARC 2");
        incoming["folders"].as_array_mut().unwrap().retain(|f| folder_id(f) != Some(3));
        incoming["folders"].as_array_mut().unwrap().push(json!({"id": 9, "name": "MEP", "parent": null}));
        incoming["files"]["7:arc.ifc"] = json!({"folder": 9});
        incoming["files"]["7:tr.ifc"] = json!({"folder": null});
        let m = a.merge_layout(7, &stored, &incoming);
        let folders = m["folders"].as_array().unwrap();
        let by = |id: u64| folders.iter().find(|f| folder_id(f) == Some(id)).cloned();
        assert_eq!(by(1).unwrap()["name"], "ARC 2");
        assert!(by(2).is_some(), "thư mục bị ẩn vẫn còn");
        assert_eq!(by(3).unwrap()["parent"], 2, "Tracage không xoá / dời được");
        assert!(by(9).is_some());
        assert_eq!(m["files"]["7:arc.ifc"]["folder"], 9);
        assert_eq!(m["files"]["7:tr.ifc"]["folder"], 3, "file chỉ xem không chuyển được");
        assert_eq!(m["files"]["7:str.ifc"]["folder"], 2, "file bị ẩn giữ nguyên");
    }

    #[test]
    fn place_and_scope_names() {
        let l = place_file(7, None, "/a/b.ifc", 4);
        assert_eq!(l["files"]["7:a/b.ifc"]["folder"], 4);
        let l = place_file(7, Some(l), "a/b.ifc", ROOT_FOLDER);
        assert_eq!(l["files"]["7:a/b.ifc"]["folder"], Value::Null);
        let names: Vec<&str> = scope_names("nha#12|cau#1#5").collect();
        assert_eq!(names, vec!["nha", "cau#1"]);
    }
}
