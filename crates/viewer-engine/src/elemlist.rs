//! Lọc và tô màu theo một danh sách cấu kiện cho sẵn.
//!
//! Người dùng dán danh sách (chép từ Excel: các cột cách nhau bằng Tab) hoặc mở file
//! Excel / CSV, chọn cột chứa giá trị và thuộc tính của mô hình để khớp (Tag, Tên, GlobalId,
//! Profile…). Có thể chọn thêm một cột "nhóm" để mỗi nhóm một màu; nếu ô của cột đó là mã màu
//! (`#FF8800`, `255,136,0`) thì dùng đúng màu ấy.

use crate::i18n::tr;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use egui::{Color32, RichText};
use ifc_core::{ElementIndex, IfcModel};
use rustc_hash::FxHashSet;

use crate::filter::{FilterAction, Key, key_combo, value_of};
use crate::io::Io;

/// Số dòng tối đa đọc từ một bảng.
const MAX_ROWS: usize = 100_000;
/// Số cột xét khi tự tìm thuộc tính khớp.
const AUTO_COLS: usize = 12;
/// Số ô mỗi cột lấy mẫu khi tự tìm.
const AUTO_SAMPLE: usize = 300;

/// Bảng màu cho các nhóm (dễ phân biệt, đủ đậm trên nền sáng).
const PALETTE: [[u8; 3]; 12] = [
    [230, 80, 60],
    [40, 120, 220],
    [60, 170, 90],
    [240, 170, 30],
    [150, 80, 200],
    [20, 170, 180],
    [220, 90, 160],
    [130, 100, 60],
    [120, 190, 40],
    [90, 90, 200],
    [240, 120, 40],
    [100, 100, 100],
];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MatchMode {
    /// Bằng nhau (không phân biệt hoa thường, khoảng trắng thừa); `*` và `?` là ký tự đại diện.
    Exact,
    /// Giá trị của cấu kiện chứa chữ trong danh sách.
    Contains,
}

/// Một trang bảng (sheet của Excel, hoặc cả file CSV / phần dán).
#[derive(Clone, Default)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<String>>,
}

impl Sheet {
    fn columns(&self) -> usize {
        self.rows.iter().map(|r| r.len()).max().unwrap_or(0)
    }
}

/// Một nhóm kết quả.
#[derive(Clone, Debug)]
pub struct Group {
    pub label: String,
    pub color: [u8; 3],
    /// Phần tử có hình thuộc nhóm.
    pub elements: Vec<ElementIndex>,
    /// Số dòng của danh sách thuộc nhóm / tìm thấy.
    pub rows: usize,
    pub found: usize,
}

/// Kết quả khớp danh sách với mô hình.
#[derive(Clone, Debug, Default)]
pub struct ListMatch {
    pub groups: Vec<Group>,
    /// Giá trị trong danh sách không khớp cấu kiện nào.
    pub missing: Vec<String>,
    pub rows: usize,
}

impl ListMatch {
    pub fn all(&self) -> Vec<ElementIndex> {
        let mut v: Vec<ElementIndex> = self.groups.iter().flat_map(|g| g.elements.iter().copied()).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Tham số đã dùng để tính kết quả (đổi thì tính lại).
#[derive(Clone, PartialEq)]
struct Params {
    stamp: usize,
    version: u64,
    sheet: usize,
    header: bool,
    value_col: usize,
    group_col: Option<usize>,
    key: Key,
    mode: MatchMode,
    colors: Vec<(String, [u8; 3])>,
}

type Loaded = Arc<Mutex<Option<Result<(String, Vec<Sheet>), String>>>>;

pub struct ListFilter {
    /// Phần dán tay.
    pub text: String,
    /// Bảng từ file (nếu đã mở file); `None` = dùng phần dán.
    file: Option<(String, Vec<Sheet>)>,
    sheet: usize,
    pasted: Sheet,
    header: bool,
    value_col: usize,
    group_col: Option<usize>,
    key: Key,
    mode: MatchMode,
    key_search: String,
    /// Màu người dùng tự đặt cho từng nhóm.
    colors: BTreeMap<String, [u8; 3]>,
    /// Màu khi không chia nhóm.
    color: [u8; 3],
    /// Tăng mỗi khi dữ liệu danh sách đổi.
    version: u64,
    /// Lần tự tìm gần nhất (version) và kết quả để hiện thông báo.
    auto_done: Option<u64>,
    auto_note: Option<String>,
    result: Option<(Params, ListMatch)>,
    loaded: Loaded,
    error: Option<String>,
}

impl Default for ListFilter {
    fn default() -> Self {
        Self {
            text: String::new(),
            file: None,
            sheet: 0,
            pasted: Sheet::default(),
            header: false,
            value_col: 0,
            group_col: None,
            key: Key::Tag,
            mode: MatchMode::Exact,
            key_search: String::new(),
            colors: BTreeMap::new(),
            color: [230, 80, 60],
            version: 0,
            auto_done: None,
            auto_note: None,
            result: None,
            loaded: Arc::new(Mutex::new(None)),
            error: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Đọc dữ liệu
// ---------------------------------------------------------------------------

/// Phần dán: mỗi dòng một cấu kiện; chép từ Excel thì các cột cách nhau bằng Tab.
pub fn parse_paste(text: &str) -> Sheet {
    let rows = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(MAX_ROWS)
        .map(|l| l.split('\t').map(|c| c.trim().to_owned()).collect())
        .collect();
    Sheet { name: tr("Phần dán").into(), rows }
}

/// Giải mã chữ: UTF-8 (bỏ BOM), nếu không phải thì coi là Windows-1252 (CSV của Excel bản Windows).
fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

/// Đọc CSV: dấu phân cách là `;`, `,` hoặc Tab (đoán theo dòng đầu), hỗ trợ ô có ngoặc kép.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let sep = [('\t', first.matches('\t').count()), (';', first.matches(';').count()), (',', first.matches(',').count())]
        .into_iter()
        .max_by_key(|&(_, n)| n)
        .filter(|&(_, n)| n > 0)
        .map(|(c, _)| c)
        .unwrap_or('\u{0}');
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.trim().is_empty() {
            cell.clear();
            quoted = true;
        } else if c == sep {
            row.push(cell.trim().to_owned());
            cell.clear();
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(cell.trim().to_owned());
            cell.clear();
            if row.iter().any(|c| !c.is_empty()) {
                rows.push(std::mem::take(&mut row));
                if rows.len() >= MAX_ROWS {
                    return rows;
                }
            } else {
                row.clear();
            }
        } else {
            cell.push(c);
        }
    }
    row.push(cell.trim().to_owned());
    if row.iter().any(|c| !c.is_empty()) {
        rows.push(row);
    }
    rows
}

/// Đọc file danh sách: Excel (xlsx, xlsm, xls, ods) hoặc chữ (csv, txt, tsv).
pub fn read_file(name: &str, bytes: Vec<u8>) -> Result<Vec<Sheet>, String> {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    if matches!(ext.as_str(), "xlsx" | "xlsm" | "xlsb" | "xls" | "ods") {
        use calamine::Reader;
        let mut wb = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(bytes)).map_err(|e| trf!("Không đọc được file Excel: {e}"; e = e))?;
        let mut sheets = Vec::new();
        for sheet_name in wb.sheet_names() {
            let Ok(range) = wb.worksheet_range(&sheet_name) else { continue };
            let rows: Vec<Vec<String>> = range
                .rows()
                .map(|r| r.iter().map(|c| c.to_string().trim().to_owned()).collect::<Vec<_>>())
                .filter(|r| r.iter().any(|c| !c.is_empty()))
                .take(MAX_ROWS)
                .collect();
            if !rows.is_empty() {
                sheets.push(Sheet { name: sheet_name, rows });
            }
        }
        if sheets.is_empty() {
            return Err(tr("File Excel không có dữ liệu.").into());
        }
        Ok(sheets)
    } else {
        let rows = parse_csv(&decode(&bytes));
        if rows.is_empty() {
            return Err(tr("File không có dữ liệu.").into());
        }
        Ok(vec![Sheet { name: name.to_owned(), rows }])
    }
}

// ---------------------------------------------------------------------------
// Khớp
// ---------------------------------------------------------------------------

/// Chuẩn hoá để so sánh: bỏ khoảng trắng thừa, chữ thường, số viết gọn (`200.0` = `200`).
pub fn norm(s: &str) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Ok(x) = t.replace(',', ".").parse::<f64>()
        && x.is_finite()
        && t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+'))
    {
        let f = format!("{:.6}", x);
        let f = f.trim_end_matches('0').trim_end_matches('.');
        return if f == "-0" { "0".into() } else { f.to_owned() };
    }
    t.to_lowercase()
}

/// So khớp có ký tự đại diện `*` (nhiều ký tự) và `?` (một ký tự).
pub fn glob(pat: &str, s: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    let (mut i, mut j) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(st) = star {
            i = st + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

/// Đọc mã màu trong ô: `#RRGGBB`, `RRGGBB`, `r,g,b`, `r;g;b`, `rgb(r,g,b)`.
pub fn parse_color(s: &str) -> Option<[u8; 3]> {
    let t = s.trim().to_lowercase();
    let hex = t.strip_prefix('#').unwrap_or(&t);
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) && (t.starts_with('#') || hex.chars().any(|c| c.is_ascii_digit())) {
        let v = u32::from_str_radix(hex, 16).ok()?;
        return Some([(v >> 16) as u8, (v >> 8) as u8, v as u8]);
    }
    let inner = t.strip_prefix("rgb(").and_then(|x| x.strip_suffix(')')).unwrap_or(&t);
    let parts: Vec<&str> = inner.split([',', ';', ' ']).filter(|p| !p.is_empty()).collect();
    if parts.len() == 3 {
        let v: Vec<u8> = parts.iter().filter_map(|p| p.parse::<u8>().ok()).collect();
        if v.len() == 3 {
            return Some([v[0], v[1], v[2]]);
        }
    }
    None
}

/// Các phần tử có hình nằm dưới `e` (gồm chính nó): khớp một cụm lắp ghép / một tầng thì lấy cả phần con.
fn geometry_under(m: &IfcModel, e: ElementIndex) -> impl Iterator<Item = ElementIndex> + '_ {
    m.descendants(e).into_iter().filter(|&x| m.element(x).has_geometry)
}

/// Khớp các dòng (giá trị, nhóm) với mô hình theo thuộc tính `key`.
/// `color_of(nhóm, thứ tự)` cho màu của nhóm. Mỗi cấu kiện chỉ thuộc nhóm đầu tiên khớp nó.
pub fn compute(m: &IfcModel, rows: &[(String, String)], key: &Key, mode: MatchMode, color_of: impl Fn(&str, usize) -> [u8; 3]) -> ListMatch {
    // Chỉ mục: giá trị chuẩn hoá -> phần tử.
    let mut index: HashMap<String, Vec<ElementIndex>> = HashMap::new();
    for e in 0..m.elements.len() as ElementIndex {
        if let Some(v) = value_of(m, e, key) {
            index.entry(norm(&v)).or_default().push(e);
        }
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut group_of: HashMap<String, usize> = HashMap::new();
    let mut taken: FxHashSet<ElementIndex> = FxHashSet::default();
    let mut missing = Vec::new();
    let mut seen_missing = HashSet::new();
    let mut cache: HashMap<String, Vec<ElementIndex>> = HashMap::new();
    for (value, group) in rows {
        let gi = *group_of.entry(group.clone()).or_insert_with(|| {
            groups.push(Group { label: group.clone(), color: color_of(group, groups.len()), elements: Vec::new(), rows: 0, found: 0 });
            groups.len() - 1
        });
        groups[gi].rows += 1;
        let q = norm(value);
        if q.is_empty() {
            continue;
        }
        let hits = cache
            .entry(q.clone())
            .or_insert_with(|| {
                let wild = q.contains('*') || q.contains('?');
                let mut hits: Vec<ElementIndex> = match mode {
                    MatchMode::Exact if !wild => index.get(&q).cloned().unwrap_or_default(),
                    MatchMode::Exact => index.iter().filter(|(k, _)| glob(&q, k)).flat_map(|(_, v)| v.iter().copied()).collect(),
                    MatchMode::Contains => index.iter().filter(|(k, _)| k.contains(&q)).flat_map(|(_, v)| v.iter().copied()).collect(),
                };
                hits.sort_unstable();
                hits
            })
            .clone();
        if hits.is_empty() {
            if seen_missing.insert(q) {
                missing.push(value.clone());
            }
            continue;
        }
        groups[gi].found += 1;
        for e in hits {
            for x in geometry_under(m, e) {
                if taken.insert(x) {
                    groups[gi].elements.push(x);
                }
            }
        }
    }
    ListMatch { groups, missing, rows: rows.len() }
}

/// Tự tìm cột và thuộc tính khớp nhiều giá trị nhất: (cột, thuộc tính, số giá trị khớp, số giá trị xét).
pub fn auto_detect(m: &IfcModel, rows: &[Vec<String>]) -> Option<(usize, Key, usize, usize)> {
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0).min(AUTO_COLS);
    // Giá trị mẫu -> các cột có giá trị đó.
    let mut sample: HashMap<String, Vec<usize>> = HashMap::new();
    let mut per_col = vec![0usize; cols];
    for (c, n) in per_col.iter_mut().enumerate() {
        let mut seen = HashSet::new();
        for r in rows {
            let Some(v) = r.get(c) else { continue };
            let q = norm(v);
            if q.is_empty() || !seen.insert(q.clone()) {
                continue;
            }
            sample.entry(q).or_default().push(c);
            *n += 1;
            if *n >= AUTO_SAMPLE {
                break;
            }
        }
    }
    if sample.is_empty() {
        return None;
    }
    let mut hits: HashMap<(usize, Key), HashSet<String>> = HashMap::new();
    let mut check = |key: Key, v: &str| {
        let q = norm(v);
        if let Some(cs) = sample.get(&q) {
            for &c in cs {
                hits.entry((c, key.clone())).or_default().insert(q.clone());
            }
        }
    };
    for e in 0..m.elements.len() as ElementIndex {
        for key in [Key::Tag, Key::Name, Key::GlobalId, Key::ObjectType, Key::TypeName, Key::Description, Key::IfcType, Key::Storey] {
            if let Some(v) = value_of(m, e, &key) {
                check(key, &v);
            }
        }
        for ps in m.property_sets_of(e) {
            for p in &ps.properties {
                let v = p.value.to_string();
                if v != "—" {
                    check(Key::Prop(ps.name.clone(), p.name.clone()), &v);
                }
            }
        }
    }
    hits.into_iter()
        .map(|((c, k), set)| (c, k, set.len()))
        // Nhiều giá trị khớp nhất; hoà thì ưu tiên tỉ lệ khớp cao, rồi thuộc tính cơ bản.
        .max_by(|a, b| {
            let ra = a.2 as f64 / per_col[a.0].max(1) as f64;
            let rb = b.2 as f64 / per_col[b.0].max(1) as f64;
            a.2.cmp(&b.2).then(ra.total_cmp(&rb)).then(b.1.cmp(&a.1)).then(b.0.cmp(&a.0))
        })
        .map(|(c, k, n)| (c, k, n, per_col[c]))
}

/// Tên cột kiểu Excel: A, B, …, Z, AA…
fn col_letter(mut i: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (i % 26) as u8) as char);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s
}

impl ListFilter {
    fn sheet(&self) -> &Sheet {
        match &self.file {
            Some((_, sheets)) => sheets.get(self.sheet).unwrap_or(&self.pasted),
            None => &self.pasted,
        }
    }

    fn data_rows(&self) -> &[Vec<String>] {
        let rows = &self.sheet().rows;
        if self.header && !rows.is_empty() { &rows[1..] } else { rows }
    }

    fn column_names(&self) -> Vec<String> {
        let sheet = self.sheet();
        (0..sheet.columns())
            .map(|c| {
                let head = sheet.rows.first().and_then(|r| r.get(c)).filter(|h| self.header && !h.is_empty());
                match head {
                    Some(h) => format!("{} · {h}", col_letter(c)),
                    None => trf!("Cột {}", col_letter(c)),
                }
            })
            .collect()
    }

    /// Dữ liệu danh sách vừa đổi: đặt lại cột, đoán dòng tiêu đề và cột nhóm.
    fn data_changed(&mut self) {
        self.version += 1;
        self.result = None;
        self.auto_note = None;
        let sheet = self.sheet().clone();
        let cols = sheet.columns();
        self.value_col = self.value_col.min(cols.saturating_sub(1));
        self.group_col = self.group_col.filter(|&c| c < cols);
        // Dòng đầu là tiêu đề nếu có ô giống tên cột thường gặp.
        let head_words = ["tag", "mark", "repère", "repere", "ký hiệu", "tên", "name", "nom", "guid", "globalid", "profile", "profil", "nhóm", "group", "groupe", "màu", "color", "colour", "couleur", "phase", "material", "vật liệu"];
        let first = sheet.rows.first();
        self.header = first.is_some_and(|r| r.iter().any(|c| head_words.iter().any(|w| c.to_lowercase().contains(w))));
        if self.header
            && let Some(r) = first
        {
            let group_words = ["nhóm", "group", "groupe", "màu", "color", "colour", "couleur"];
            self.group_col = r.iter().position(|c| group_words.iter().any(|w| c.to_lowercase().contains(w)));
        }
    }

    fn color_of(&self, label: &str, i: usize) -> [u8; 3] {
        if self.group_col.is_none() {
            return self.color;
        }
        self.colors.get(label).copied().or_else(|| parse_color(label)).unwrap_or(PALETTE[i % PALETTE.len()])
    }

    fn params(&self, m: &IfcModel) -> Params {
        Params {
            stamp: m.elements.len() * 31 + m.property_sets.len(),
            version: self.version,
            sheet: self.sheet,
            header: self.header,
            value_col: self.value_col,
            group_col: self.group_col,
            key: self.key.clone(),
            mode: self.mode,
            colors: self.colors.iter().map(|(k, v)| (k.clone(), *v)).chain(std::iter::once((String::new(), self.color))).collect(),
        }
    }

    /// Kết quả khớp hiện tại (tính lại khi cần).
    pub fn matched(&mut self, m: &IfcModel) -> &ListMatch {
        let p = self.params(m);
        if self.result.as_ref().is_none_or(|(old, _)| *old != p) {
            let rows: Vec<(String, String)> = self
                .data_rows()
                .iter()
                .map(|r| {
                    let v = r.get(self.value_col).cloned().unwrap_or_default();
                    let g = match self.group_col {
                        Some(c) => r.get(c).cloned().filter(|g| !g.is_empty()).unwrap_or_else(|| tr("(trống)").into()),
                        None => String::new(),
                    };
                    (v, g)
                })
                .filter(|(v, _)| !v.trim().is_empty())
                .collect();
            let res = compute(m, &rows, &self.key, self.mode, |g, i| self.color_of(g, i));
            self.result = Some((p, res));
        }
        &self.result.as_ref().unwrap().1
    }

    fn run_auto(&mut self, m: &IfcModel) {
        self.auto_done = Some(self.version);
        let rows = self.data_rows().to_vec();
        match auto_detect(m, &rows) {
            Some((c, k, n, total)) => {
                self.auto_note = Some(trf!("Tự nhận: cột {} khớp thuộc tính «{}» ({n}/{total} giá trị mẫu).", col_letter(c), k.label(); n = n, total = total));
                self.value_col = c;
                if self.group_col == Some(c) {
                    self.group_col = None;
                }
                self.key = k;
            }
            None => self.auto_note = Some(tr("Không tìm thấy thuộc tính nào khớp với danh sách. Hãy chọn tay cột và thuộc tính.").into()),
        }
    }

    /// Vẽ phần lọc theo danh sách. `keys`: các thuộc tính có trong mô hình.
    pub fn ui(&mut self, ui: &mut egui::Ui, m: &IfcModel, keys: &[(Key, u32)], io: &Io) -> Option<FilterAction> {
        // File vừa đọc xong.
        let done = self.loaded.lock().ok().and_then(|mut l| l.take());
        match done {
            Some(Ok((name, sheets))) => {
                self.file = Some((name, sheets));
                self.sheet = 0;
                self.error = None;
                self.data_changed();
            }
            Some(Err(e)) => self.error = Some(e),
            None => {}
        }

        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button(crate::icons::rich(tr("📂 Mở Excel / CSV…"))).clicked() {
                let slot = self.loaded.clone();
                io.pick_file(tr("Danh sách"), &["xlsx", "xlsm", "xls", "ods", "csv", "txt", "tsv"], move |name, bytes| {
                    let r = read_file(&name, bytes).map(|s| (name, s));
                    if let Ok(mut l) = slot.lock() {
                        *l = Some(r);
                    }
                });
            }
            if self.file.is_some() && ui.button(crate::icons::rich(tr("✏ Dán tay"))).on_hover_text(tr("Bỏ file, dùng danh sách dán tay")).clicked() {
                self.file = None;
                self.data_changed();
            }
        });
        if let Some(e) = &self.error {
            ui.colored_label(Color32::from_rgb(200, 50, 40), e);
        }

        let mut sheet_changed = false;
        if let Some((name, sheets)) = &self.file {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("\u{E23A} {name}")).strong());
                if sheets.len() > 1 {
                    egui::ComboBox::from_id_salt("list-sheet").selected_text(&sheets[self.sheet.min(sheets.len() - 1)].name).show_ui(ui, |ui| {
                        for (i, s) in sheets.iter().enumerate() {
                            if ui.selectable_value(&mut self.sheet, i, &s.name).changed() {
                                sheet_changed = true;
                            }
                        }
                    });
                }
            });
        } else {
            let r = ui.add(
                egui::TextEdit::multiline(&mut self.text)
                    .hint_text(tr("Dán danh sách vào đây, mỗi dòng một cấu kiện.\nChép nhiều cột từ Excel cũng được (vd: Tag ⇥ Nhóm)."))
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            if r.changed() {
                self.pasted = parse_paste(&self.text);
                sheet_changed = true;
            }
        }
        if sheet_changed {
            self.data_changed();
        }

        let total_rows = self.sheet().rows.len();
        if total_rows == 0 {
            ui.weak(tr("Chưa có danh sách."));
            return None;
        }
        // Lần đầu có dữ liệu mới: tự tìm thuộc tính khớp.
        if self.auto_done != Some(self.version) {
            self.run_auto(m);
        }

        let names = self.column_names();
        let mut changed = false;
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut self.header, tr("Dòng đầu là tiêu đề")).changed();
            ui.weak(trf!("{} dòng", self.data_rows().len()));
        });
        egui::Grid::new("list-grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label(tr("Cột giá trị:"));
            egui::ComboBox::from_id_salt("list-value-col")
                .selected_text(names.get(self.value_col).cloned().unwrap_or_default())
                .width(220.0)
                .show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        changed |= ui.selectable_value(&mut self.value_col, i, n).changed();
                    }
                });
            ui.end_row();

            ui.label(tr("Khớp với:"));
            ui.horizontal(|ui| {
                if let Some(k) = key_combo(ui, ui.make_persistent_id("list-key"), keys, &self.key, &mut self.key_search) {
                    self.key = k;
                }
                if ui.small_button(crate::icons::rich(tr("🔍 Tự tìm"))).on_hover_text(tr("Tìm cột và thuộc tính khớp nhiều giá trị nhất")).clicked() {
                    self.run_auto(m);
                }
            });
            ui.end_row();

            ui.label(tr("Cách khớp:"));
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.mode, MatchMode::Exact, tr("Đúng bằng")).on_hover_text(tr("Không phân biệt hoa thường. Dùng * hoặc ? làm ký tự đại diện, vd: HEA*"));
                ui.radio_value(&mut self.mode, MatchMode::Contains, tr("Chứa"));
            });
            ui.end_row();

            ui.label(tr("Cột nhóm / màu:"));
            let current = match self.group_col {
                Some(c) => names.get(c).cloned().unwrap_or_default(),
                None => tr("(không chia nhóm)").into(),
            };
            egui::ComboBox::from_id_salt("list-group-col").selected_text(current).width(220.0).show_ui(ui, |ui| {
                changed |= ui.selectable_value(&mut self.group_col, None, tr("(không chia nhóm)")).changed();
                for (i, n) in names.iter().enumerate() {
                    changed |= ui.selectable_value(&mut self.group_col, Some(i), n).changed();
                }
            });
            ui.end_row();
        });
        if changed {
            self.result = None;
        }
        if let Some(n) = &self.auto_note {
            ui.weak(n);
        }

        // Kết quả.
        let res = self.matched(m).clone();
        let all = res.all();
        let found: usize = res.groups.iter().map(|g| g.found).sum();
        ui.add_space(4.0);
        ui.label(
            RichText::new(trf!("Khớp: {} cấu kiện · {found}/{} dòng tìm thấy", all.len(), res.rows; found = found))
                .strong()
                .color(Color32::from_rgb(30, 100, 200)),
        );

        if self.group_col.is_some() {
            egui::ScrollArea::vertical().id_salt("list-groups").max_height(180.0).show(ui, |ui| {
                for g in &res.groups {
                    ui.horizontal(|ui| {
                        let mut c = g.color;
                        if ui.color_edit_button_srgb(&mut c).changed() {
                            self.colors.insert(g.label.clone(), c);
                        }
                        ui.label(RichText::new(&g.label).strong());
                        ui.weak(trf!("{} cấu kiện · {}/{} dòng", g.elements.len(), g.found, g.rows));
                        ui.add_enabled_ui(!g.elements.is_empty(), |ui| {
                            if ui.small_button("\u{E1D6}").on_hover_text(tr("Chỉ hiện nhóm này")).clicked() {
                                action = Some(FilterAction::Isolate(g.elements.clone()));
                            }
                            if ui.small_button("\u{E29A}").on_hover_text(tr("Chọn nhóm này")).clicked() {
                                action = Some(FilterAction::Select(g.elements.clone()));
                            }
                        });
                    });
                }
            });
        }

        if !res.missing.is_empty() {
            egui::CollapsingHeader::new(RichText::new(trf!("⚠ Không tìm thấy ({})", res.missing.len())).color(Color32::from_rgb(200, 110, 20)))
                .id_salt("list-missing")
                .show(ui, |ui| {
                    if ui.small_button(crate::icons::rich(tr("📋 Chép danh sách"))).clicked() {
                        ui.ctx().copy_text(res.missing.join("\n"));
                    }
                    egui::ScrollArea::vertical().id_salt("list-missing-scroll").max_height(140.0).show(ui, |ui| {
                        for v in res.missing.iter().take(500) {
                            ui.label(v);
                        }
                        if res.missing.len() > 500 {
                            ui.weak(trf!("… và {} giá trị nữa", res.missing.len() - 500));
                        }
                    });
                });
        }

        ui.add_enabled_ui(!all.is_empty(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button(crate::icons::rich(tr("🎯 Chỉ hiện"))).clicked() {
                    action = Some(FilterAction::Isolate(all.clone()));
                }
                if ui.button(crate::icons::rich(tr("🙈 Ẩn"))).clicked() {
                    action = Some(FilterAction::Hide(all.clone()));
                }
                if ui.button(crate::icons::rich(tr("👻 Trong suốt phần còn lại"))).clicked() {
                    action = Some(FilterAction::GhostOthers(all.clone()));
                }
                if ui.button(crate::icons::rich(tr("👆 Chọn"))).clicked() {
                    action = Some(FilterAction::Select(all.clone()));
                }
            });
            ui.horizontal(|ui| {
                if self.group_col.is_none() {
                    ui.color_edit_button_srgb(&mut self.color);
                }
                let label = if self.group_col.is_some() { tr("🎨 Tô màu theo nhóm") } else { tr("🎨 Tô màu") };
                if ui.button(label).clicked() {
                    let res = self.matched(m).clone();
                    action = Some(FilterAction::ColorGroups(res.groups.into_iter().map(|g| (g.elements, g.color)).collect()));
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button(crate::icons::rich(tr("🧽 Bỏ màu đã tô"))).clicked() {
                action = Some(FilterAction::ClearColors);
            }
            if ui.button(crate::icons::rich(tr("↺ Bỏ lọc"))).on_hover_text(tr("Hiện lại tất cả, bỏ trong suốt")).clicked() {
                action = Some(FilterAction::Reset);
            }
        });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> IfcModel {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
        let bytes = std::fs::read(path).unwrap();
        ifc_core::load(&bytes, &|_| {}).unwrap().model
    }

    #[test]
    fn norm_and_glob() {
        assert_eq!(norm("  HEA   200 "), "hea 200");
        assert_eq!(norm("200.0"), "200");
        assert_eq!(norm("0,50"), "0.5");
        assert!(glob("hea*", "hea200"));
        assert!(glob("c?.2", "c1.2"));
        assert!(!glob("c?.2", "c12.2"));
        assert!(glob("*trục*", "tường trục a"));
    }

    #[test]
    fn csv_and_colors() {
        let rows = parse_csv("Tag;Nhóm\r\nC1;\"A; B\"\r\n\r\nC2;B\n");
        assert_eq!(rows, vec![vec!["Tag", "Nhóm"], vec!["C1", "A; B"], vec!["C2", "B"]]);
        assert_eq!(parse_csv("a,b\n1,2").len(), 2);
        assert_eq!(parse_color("#FF8800"), Some([255, 136, 0]));
        assert_eq!(parse_color("255, 136, 0"), Some([255, 136, 0]));
        assert_eq!(parse_color("rgb(1;2;3)"), Some([1, 2, 3]));
        assert_eq!(parse_color("Kết cấu"), None);
        assert_eq!(decode(b"Mat\xe9riau"), "Matériau");
        assert_eq!(col_letter(0), "A");
        assert_eq!(col_letter(27), "AB");
    }

    #[test]
    fn reads_excel_file() {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("Danh sách").unwrap();
        ws.write(0, 0, "Repère").unwrap();
        ws.write(0, 1, "Groupe").unwrap();
        ws.write(1, 0, "C1").unwrap();
        ws.write(1, 1, "Kết cấu").unwrap();
        ws.write(2, 0, 200).unwrap();
        let bytes = wb.save_to_buffer().unwrap();
        let sheets = read_file("ds.xlsx", bytes).unwrap();
        assert_eq!(sheets.len(), 1);
        assert_eq!(sheets[0].name, "Danh sách");
        assert_eq!(sheets[0].rows, vec![vec!["Repère", "Groupe"], vec!["C1", "Kết cấu"], vec!["200", ""]]);
        // Đoán dòng tiêu đề và cột nhóm.
        let mut f = ListFilter { file: Some(("ds.xlsx".into(), sheets)), ..Default::default() };
        f.data_changed();
        assert!(f.header);
        assert_eq!(f.group_col, Some(1));
        assert_eq!(f.data_rows().len(), 2);
    }

    #[test]
    fn list_matches_and_groups() {
        let m = fixture();
        let names: Vec<String> =
            (0..m.elements.len() as u32).filter(|&e| m.element(e).ifc_type == "IfcColumn").filter_map(|e| m.element(e).name.clone()).collect();
        assert!(names.len() >= 3);
        // 2 cột nhóm A, 1 cột nhóm B (viết hoa khác), 1 giá trị không có.
        let rows = vec![
            (names[0].clone(), "A".to_owned()),
            (names[1].clone(), "A".to_owned()),
            (names[2].to_uppercase(), "B".to_owned()),
            ("Không có cấu kiện này".to_owned(), "B".to_owned()),
        ];
        let r = compute(&m, &rows, &Key::Name, MatchMode::Exact, |_, i| PALETTE[i]);
        assert_eq!(r.groups.len(), 2);
        assert_eq!(r.groups[0].elements.len(), 2);
        assert_eq!(r.groups[1].elements.len(), 1);
        assert_eq!(r.groups[1].found, 1);
        assert_eq!(r.missing, vec!["Không có cấu kiện này".to_owned()]);
        // Ký tự đại diện lấy mọi cột.
        let r = compute(&m, &[("Cột*".to_owned(), String::new())], &Key::Name, MatchMode::Exact, |_, _| [0; 3]);
        assert_eq!(r.all().len(), names.len());
        // Tự tìm: danh sách tên cột ở cột B.
        let table: Vec<Vec<String>> = names.iter().map(|n| vec!["x".to_owned(), n.clone()]).collect();
        let (c, k, n, _) = auto_detect(&m, &table).unwrap();
        assert_eq!((c, k), (1, Key::Name));
        assert!(n >= 3);
    }
}
