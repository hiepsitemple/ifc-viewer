//! Đa ngôn ngữ giao diện.
//!
//! Chuỗi trong code viết bằng tiếng Việt và bọc bằng `tr("…")` hoặc `trf!("…", …)`.
//! Bản dịch nằm trong `i18n.tsv` (cột: vi, en, fr, es, ja, ru). Thiếu bản dịch thì
//! hiện nguyên tiếng Việt; test `every_string_is_translated` bắt lỗi này lúc build.

use std::collections::HashMap;
use std::fmt::{Display, Write as _};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    En,
    Vi,
    Fr,
    Es,
    Ja,
    Ru,
}

impl Lang {
    pub const ALL: [Lang; 6] = [Lang::En, Lang::Vi, Lang::Fr, Lang::Es, Lang::Ja, Lang::Ru];
    /// Thứ tự trong ô chọn ngôn ngữ (tiếng Việt cuối cùng).
    pub const MENU: [Lang; 6] = [Lang::En, Lang::Fr, Lang::Es, Lang::Ja, Lang::Ru, Lang::Vi];

    /// Tên ngôn ngữ viết bằng chính ngôn ngữ đó.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Vi => "Tiếng Việt",
            Lang::Fr => "Français",
            Lang::Es => "Español",
            Lang::Ja => "日本語 (Japanese)",
            Lang::Ru => "Русский",
        }
    }

    /// Cột trong bảng dịch (tiếng Việt là khoá, không có cột riêng).
    fn column(self) -> Option<usize> {
        match self {
            Lang::Vi => None,
            Lang::En => Some(0),
            Lang::Fr => Some(1),
            Lang::Es => Some(2),
            Lang::Ja => Some(3),
            Lang::Ru => Some(4),
        }
    }

    fn code(self) -> u8 {
        Lang::ALL.iter().position(|l| *l == self).unwrap_or(0) as u8
    }
}

/// Ngôn ngữ đang dùng. Mặc định tiếng Việt (không tra bảng) cho test;
/// ứng dụng đặt lại theo tuỳ chỉnh (mặc định tiếng Anh) ngay khi khởi động.
static LANG: AtomicU8 = AtomicU8::new(1);

pub fn set_lang(l: Lang) {
    LANG.store(l.code(), Ordering::Relaxed);
}

pub fn lang() -> Lang {
    Lang::ALL.get(LANG.load(Ordering::Relaxed) as usize).copied().unwrap_or_default()
}

/// Tên quyền (Xem / Sửa / Quản lý) đã dịch.
pub fn role(r: api_types::Role) -> &'static str {
    match r {
        api_types::Role::Viewer => tr("Xem"),
        api_types::Role::Editor => tr("Sửa"),
        api_types::Role::Manager => tr("Quản lý"),
    }
}

const TABLE_SRC: &str = include_str!("../i18n.tsv");

/// Khoá (tiếng Việt trong code) → [tiếng Việt, en, fr, es, ja, ru], emoji đã đổi thành biểu tượng.
type Table = HashMap<String, [String; 6]>;

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| parse_table(TABLE_SRC))
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

fn parse_table(src: &str) -> Table {
    let mut t = Table::new();
    for line in src.lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 6 {
            continue;
        }
        let key = unescape(cols[0]);
        let tr = std::array::from_fn(|i| crate::icons::subst(&if i == 0 { key.clone() } else { unescape(cols[i]) }));
        t.insert(key, tr);
    }
    t
}

/// Dịch một chuỗi cố định (khoá là chuỗi tiếng Việt trong code).
pub fn tr(key: &'static str) -> &'static str {
    let col = lang().column().map_or(0, |c| c + 1);
    match table().get(key) {
        Some(row) if !row[col].is_empty() => row[col].as_str(),
        Some(row) => row[0].as_str(),
        None => untranslated(key),
    }
}

/// Chuỗi không có trong bảng: chỉ đổi emoji (giữ lại để trả `&'static str`).
fn untranslated(key: &'static str) -> &'static str {
    use std::sync::Mutex;
    static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static str>>> = OnceLock::new();
    let mut c = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    c.entry(key).or_insert_with(|| {
        let s = crate::icons::subst(key);
        if s == key { key } else { Box::leak(s.into_boxed_str()) }
    })
}

/// Dịch một chuỗi không cố định (ví dụ thông báo lỗi server gửi về).
/// Không có trong bảng thì giữ nguyên.
pub fn tr_dyn(key: &str) -> String {
    let col = lang().column().map_or(0, |c| c + 1);
    match table().get(key) {
        Some(row) if !row[col].is_empty() => row[col].clone(),
        Some(row) => row[0].clone(),
        None if col == 0 => key.to_owned(),
        None => tr_template(key, col).unwrap_or_else(|| key.to_owned()),
    }
}

/// Chuỗi có tham số đã điền sẵn (ví dụ lỗi server "mật khẩu tối thiểu 8 ký tự"): tìm mẫu
/// trong bảng có cùng phần chữ (`{…}` khớp với bất kỳ đoạn nào), rồi điền lại tham số vào
/// bản dịch theo tên (hoặc theo thứ tự với `{}`).
fn tr_template(text: &str, col: usize) -> Option<String> {
    for (key, row) in table() {
        if !key.contains('{') || row[col].is_empty() {
            continue;
        }
        let Some(values) = match_template(key, text) else { continue };
        let mut out = row[col].clone();
        // Giá trị cũng có thể là chữ cần dịch (ví dụ tên quyền "Sửa").
        let values: Vec<(String, String)> = values
            .into_iter()
            .map(|(n, v)| {
                let t = table().get(v.as_str()).map(|r| if r[col].is_empty() { v.clone() } else { r[col].clone() }).unwrap_or(v);
                (n, t)
            })
            .collect();
        let mut anon = values.iter().filter(|(n, _)| n.is_empty()).map(|(_, v)| v.as_str());
        for (name, value) in &values {
            if !name.is_empty() {
                out = out.replace(&format!("{{{name}}}"), value);
            }
        }
        while let Some(i) = out.find("{}") {
            let Some(v) = anon.next() else { break };
            out.replace_range(i..i + 2, v);
        }
        return Some(out);
    }
    None
}

/// Khớp `text` với mẫu `key` (`{ten}` / `{}` là chỗ trống). Trả về (tên, giá trị) theo thứ tự.
fn match_template(key: &str, text: &str) -> Option<Vec<(String, String)>> {
    // Tách mẫu thành các đoạn chữ cố định và tên tham số.
    let mut parts: Vec<(&str, Option<&str>)> = Vec::new();
    let mut rest = key;
    while let Some(a) = rest.find('{') {
        let b = rest[a..].find('}')? + a;
        let name = rest[a + 1..b].split(':').next().unwrap_or("");
        parts.push((&rest[..a], Some(name)));
        rest = &rest[b + 1..];
    }
    parts.push((rest, None));
    let mut pos = 0;
    let mut values = Vec::new();
    let mut pending: Option<&str> = None;
    for (lit, name) in parts {
        match pending.take() {
            None => {
                if !text[pos..].starts_with(lit) {
                    return None;
                }
                pos += lit.len();
            }
            Some(n) => {
                // Tham số trước đó kéo dài tới lần xuất hiện đầu tiên của đoạn chữ này
                // (đoạn cuối thì phải khớp đúng phần đuôi).
                let at = if name.is_none() {
                    if !text[pos..].ends_with(lit) {
                        return None;
                    }
                    text.len() - lit.len()
                } else if lit.is_empty() {
                    return None;
                } else {
                    pos + text[pos..].find(lit)?
                };
                values.push((n.to_owned(), text[pos..at].to_owned()));
                pos = at + lit.len();
            }
        }
        pending = name;
    }
    (pos == text.len()).then_some(values)
}

/// Điền tham số vào mẫu đã dịch: `{}` theo thứ tự, `{0}` theo vị trí, `{ten}` theo tên,
/// `{:.1}` / `{ten:.1}` để làm tròn số; `{{` `}}` là dấu ngoặc.
pub fn fmt(t: &str, pos: &[&dyn Display], named: &[(&str, &dyn Display)]) -> String {
    let b = t.as_bytes();
    let mut out = String::with_capacity(t.len() + 16);
    let mut next = 0;
    let mut i = 0;
    while i < t.len() {
        match b[i] {
            b'{' if b.get(i + 1) == Some(&b'{') => {
                out.push('{');
                i += 2;
            }
            b'}' if b.get(i + 1) == Some(&b'}') => {
                out.push('}');
                i += 2;
            }
            b'{' if t[i + 1..].contains('}') => {
                let end = i + 1 + t[i + 1..].find('}').unwrap();
                let inner = &t[i + 1..end];
                let (name, spec) = inner.split_once(':').unwrap_or((inner, ""));
                let arg = if name.is_empty() {
                    next += 1;
                    pos.get(next - 1).copied()
                } else if let Ok(n) = name.parse::<usize>() {
                    pos.get(n).copied()
                } else {
                    named.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
                };
                match (arg, spec.strip_prefix('.').and_then(|p| p.parse::<usize>().ok())) {
                    (Some(a), Some(p)) => {
                        let _ = write!(out, "{a:.p$}");
                    }
                    (Some(a), None) => {
                        let _ = write!(out, "{a}");
                    }
                    (None, _) => out.push_str(&t[i..=end]),
                }
                i = end + 1;
            }
            _ => {
                let ch = t[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

/// `trf!("Đã mở {} trong {:.1} s", ten, giay; n = n)`: dịch rồi điền tham số.
/// Tham số theo thứ tự đứng trước, tham số theo tên đứng sau dấu `;`.
#[macro_export]
macro_rules! trf {
    ($lit:literal $(, $pos:expr)* $(; $($name:ident = $val:expr),+ )? $(,)?) => {
        $crate::i18n::fmt(
            $crate::i18n::tr($lit),
            &[$(&$pos as &dyn ::std::fmt::Display),*],
            &[$($((stringify!($name), &$val as &dyn ::std::fmt::Display)),+)?],
        )
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn filled_in_messages_are_matched_against_templates() {
        let v = super::match_template("mật khẩu tối thiểu {MIN_PASSWORD} ký tự", "mật khẩu tối thiểu 8 ký tự").unwrap();
        assert_eq!(v, vec![("MIN_PASSWORD".to_owned(), "8".to_owned())]);
        let v = super::match_template("cần quyền \"{}\" trong dự án", "cần quyền \"Sửa\" trong dự án").unwrap();
        assert_eq!(v[0].1, "Sửa");
        assert!(super::match_template("mật khẩu tối thiểu {n} ký tự", "tên nhóm đã có").is_none());
        assert!(super::match_template("{n} ghi chú", "3 ghi chú khác").is_none());
    }

    use super::*;

    #[test]
    fn fmt_fills_placeholders() {
        let n = 3;
        assert_eq!(fmt("{} và {n} ({:.1})", &[&"a", &2.345], &[("n", &n)]), "a và 3 (2.3)");
        assert_eq!(fmt("{1} {0} {{x}}", &[&"a", &"b"], &[]), "b a {x}");
        assert_eq!(fmt("{x:.0} mm", &[], &[("x", &12.6)]), "13 mm");
    }

    /// Mọi chuỗi `tr("…")` / `trf!("…")` trong code phải có đủ 5 bản dịch,
    /// và mỗi bản dịch giữ đúng các tham số `{…}` của bản gốc.
    #[test]
    fn every_string_is_translated() {
        let t = table();
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let mut missing = Vec::new();
        let mut bad = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            // Bỏ dòng chú thích (ví dụ trong tài liệu của module này).
            // Phần test (`#[cfg(test)]`) không tính.
            let src = src.split("#[cfg(test)]").next().unwrap_or("");
            let code: String = src.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
            for key in source_keys(&code) {
                match t.get(&key) {
                    None => missing.push(key),
                    Some(row) => {
                        let want = placeholders(&key);
                        for (i, tr) in row.iter().enumerate().skip(1) {
                            if tr.is_empty() || placeholders(tr) != want {
                                bad.push(format!("{key} [cột {}]: {tr}", i + 1));
                            }
                        }
                    }
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "{} chuỗi chưa có trong i18n.tsv:\n{}", missing.len(), missing.join("\n"));
        assert!(bad.is_empty(), "bản dịch thiếu hoặc sai tham số:\n{}", bad.join("\n"));
    }

    /// Các chuỗi trong `tr("…")` và `trf!("…"` của một file nguồn (đã bỏ escape).
    fn source_keys(src: &str) -> Vec<String> {
        let mut out = Vec::new();
        for pat in ["tr(", "trf!("] {
            let mut rest = src;
            while let Some(p) = rest.find(pat) {
                // Bỏ qua `xxtr(` (vd. `attr(`) – chỉ nhận khi đứng sau ký tự không phải chữ.
                let before = rest[..p].chars().next_back();
                rest = &rest[p + pat.len()..];
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                // Chuỗi có thể nằm ở dòng sau: `trf!(\n    "…"`.
                let trimmed = rest.trim_start();
                let Some(lit) = trimmed.strip_prefix('"') else { continue };
                rest = lit;
                let mut end = 0;
                let b = rest.as_bytes();
                while end < b.len() && b[end] != b'"' {
                    end += if b[end] == b'\\' { 2 } else { 1 };
                }
                out.push(unescape(&rest[..end]));
            }
        }
        out
    }

    /// Tập tham số của một mẫu: tên (`{n}`) giữ nguyên, `{}` / `{0}` tính theo vị trí.
    fn placeholders(s: &str) -> Vec<String> {
        let mut v = Vec::new();
        let mut next = 0;
        let s = s.replace("{{", "").replace("}}", "");
        let mut rest = s.as_str();
        while let Some(a) = rest.find('{') {
            let Some(b) = rest[a..].find('}') else { break };
            let inner = &rest[a + 1..a + b];
            let name = inner.split(':').next().unwrap_or("");
            v.push(if name.is_empty() {
                next += 1;
                format!("#{}", next - 1)
            } else if name.parse::<usize>().is_ok() {
                format!("#{name}")
            } else {
                name.to_owned()
            });
            rest = &rest[a + b + 1..];
        }
        v.sort();
        v
    }
}
