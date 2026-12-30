//! Trao đổi ghi chú với phần mềm khác theo chuẩn BCF 2.1 (Tekla, Revit, Navisworks,
//! Solibri, BIMcollab…): mỗi ghi chú là một "topic" có tiêu đề, mô tả, trạng thái, các câu
//! trả lời, cấu kiện liên quan (GlobalId) và một góc camera nhìn vào cấu kiện.

use std::io::{Read, Write};

use glam::Vec3;

use crate::notes::{Note, STATUS_DONE, STATUS_OPEN};

/// Giờ hiện tại (giây Unix).
pub fn now() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        (js_sys::Date::now() / 1000.0) as i64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }
}

/// Góc camera của một topic (toạ độ cảnh, mét).
pub struct Camera {
    pub eye: Vec3,
    pub dir: Vec3,
    pub fov_deg: f32,
}

/// Một topic đọc được từ file BCF.
pub struct Topic {
    pub title: String,
    pub description: String,
    pub done: bool,
    pub author: String,
    pub created: i64,
    pub guids: Vec<String>,
    pub camera: Option<Camera>,
    pub comments: Vec<api_types::NoteReply>,
}

// ---------------------------------------------------------------------------
// Xuất
// ---------------------------------------------------------------------------

/// Ghi các ghi chú ra file `.bcf` (zip). `origin`: gốc toạ độ của mô hình (cộng vào để ra
/// toạ độ thật của file IFC). `view_dir`: hướng nhìn dùng cho góc camera của mỗi topic.
pub fn export(notes: &[Note], ifc_file: &str, origin: [f64; 3], view_dir: Vec3, fov_deg: f32, now: i64) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let err = |e: zip::result::ZipError| e.to_string();
    zip.start_file("bcf.version", opts).map_err(err)?;
    zip.write_all(br#"<?xml version="1.0" encoding="UTF-8"?>
<Version VersionId="2.1"><DetailedVersion>2.1</DetailedVersion></Version>
"#)
    .map_err(|e| e.to_string())?;
    let dir = if view_dir.length_squared() > 1e-6 { view_dir.normalize() } else { Vec3::new(1.0, 1.0, -0.7).normalize() };
    let o = Vec3::new(origin[0] as f32, origin[1] as f32, origin[2] as f32);
    for (i, n) in notes.iter().enumerate() {
        let topic = guid(now, i as u64 * 3);
        let vp = guid(now, i as u64 * 3 + 1);
        let created = if n.created > 0 { n.created } else { now };
        let author = n.author.clone().unwrap_or_else(|| "IFC Viewer".into());
        let (title, desc) = split_title(&n.text);
        let status = if n.is_done() { "Closed" } else { "Open" };
        let mut m = String::new();
        m.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Markup>\n");
        m.push_str(&format!("  <Header><File isExternal=\"true\"><Filename>{}</Filename></File></Header>\n", esc(ifc_file)));
        m.push_str(&format!("  <Topic Guid=\"{topic}\" TopicType=\"Issue\" TopicStatus=\"{status}\">\n"));
        m.push_str(&format!("    <Title>{}</Title>\n", esc(&title)));
        m.push_str(&format!("    <CreationDate>{}</CreationDate>\n", iso_time(created)));
        m.push_str(&format!("    <CreationAuthor>{}</CreationAuthor>\n", esc(&author)));
        if !desc.is_empty() {
            m.push_str(&format!("    <Description>{}</Description>\n", esc(&desc)));
        }
        m.push_str("  </Topic>\n");
        for (k, r) in n.replies.iter().enumerate() {
            let cg = guid(now, (i as u64) << 20 | (k as u64 + 7));
            m.push_str(&format!(
                "  <Comment Guid=\"{cg}\">\n    <Date>{}</Date>\n    <Author>{}</Author>\n    <Comment>{}</Comment>\n    <Viewpoint Guid=\"{vp}\"/>\n  </Comment>\n",
                iso_time(r.time),
                esc(&r.author),
                esc(&r.text)
            ));
        }
        m.push_str(&format!("  <Viewpoints Guid=\"{vp}\"><Viewpoint>viewpoint.bcfv</Viewpoint></Viewpoints>\n</Markup>\n"));

        // Camera nhìn vào điểm ghi chú theo hướng nhìn hiện tại, lùi ra 12 m.
        let anchor = Vec3::from(n.anchor) + o;
        let eye = anchor - dir * 12.0;
        let up = if dir.z.abs() > 0.99 { Vec3::Y } else { (Vec3::Z - dir * dir.z).normalize() };
        let mut v = String::new();
        v.push_str(&format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<VisualizationInfo Guid=\"{vp}\">\n"));
        v.push_str("  <Components>\n");
        if let Some(g) = &n.global_id {
            v.push_str(&format!("    <Selection><Component IfcGuid=\"{}\"/></Selection>\n", esc(g)));
        }
        v.push_str("    <Visibility DefaultVisibility=\"true\"/>\n  </Components>\n");
        v.push_str(&format!(
            "  <PerspectiveCamera>\n    <CameraViewPoint>{}</CameraViewPoint>\n    <CameraDirection>{}</CameraDirection>\n    <CameraUpVector>{}</CameraUpVector>\n    <FieldOfView>{fov_deg:.1}</FieldOfView>\n  </PerspectiveCamera>\n</VisualizationInfo>\n",
            xyz(eye),
            xyz(dir),
            xyz(up)
        ));
        zip.start_file(format!("{topic}/markup.bcf"), opts).map_err(err)?;
        zip.write_all(m.as_bytes()).map_err(|e| e.to_string())?;
        zip.start_file(format!("{topic}/viewpoint.bcfv"), opts).map_err(err)?;
        zip.write_all(v.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(zip.finish().map_err(err)?.into_inner())
}

/// Dòng đầu làm tiêu đề (tối đa 120 ký tự), phần còn lại làm mô tả.
fn split_title(text: &str) -> (String, String) {
    let text = text.trim();
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let first = first.trim();
    if first.chars().count() <= 120 {
        (first.to_owned(), rest.trim().to_owned())
    } else {
        (first.chars().take(117).collect::<String>() + "…", text.to_owned())
    }
}

fn xyz(p: Vec3) -> String {
    format!("<X>{:.4}</X><Y>{:.4}</Y><Z>{:.4}</Z>", p.x, p.y, p.z)
}

/// GUID dạng chuẩn (8-4-4-4-12), phiên bản 4. Trộn 64-bit giống nhau trên mọi nền tảng (bản
/// web là 32-bit), cộng một hạt giống ngẫu nhiên mỗi lần chạy để hai lần xuất không trùng.
pub(crate) fn guid(now: i64, n: u64) -> String {
    fn mix(mut z: u64) -> u64 {
        z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    static SEED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let seed = *SEED.get_or_init(|| {
        #[cfg(target_arch = "wasm32")]
        let r = (js_sys::Math::random() * 9.007_199_254_740_991e15) as u64 ^ (js_sys::Date::now() as u64).rotate_left(32);
        #[cfg(not(target_arch = "wasm32"))]
        let r = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0) ^ std::process::id() as u64;
        mix(r)
    });
    let x = mix(seed ^ (now as u64).rotate_left(17) ^ n.wrapping_mul(0x2545_f491_4f6c_dd1d));
    let y = mix(x ^ 0x5851_f42d_4c95_7f2d);
    // Phiên bản 4, biến thể RFC 4122.
    let y = (y & 0x0fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    let x = (x & 0xffff_ffff_ffff_0fff) | 0x0000_0000_0000_4000;
    format!("{:08x}-{:04x}-{:04x}-{:04x}-{:012x}", x >> 32, (x >> 16) & 0xffff, x & 0xffff, y >> 48, y & 0xffff_ffff_ffff)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn unesc(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix("<![CDATA[").and_then(|x| x.strip_suffix("]]>")).unwrap_or(s);
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#xA;", "\n").replace("&#10;", "\n").replace("&amp;", "&")
}

/// Giờ UTC dạng ISO 8601.
fn iso_time(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

/// Đọc giờ ISO 8601 ("2026-12-27T03:27:00Z", "+01:00", có hoặc không phần lẻ giây).
fn parse_time(s: &str) -> i64 {
    let s = s.trim();
    let num = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok());
    let (Some(y), Some(m), Some(d)) = (num(0, 4), num(5, 7), num(8, 10)) else { return 0 };
    let (hh, mm, ss) = (num(11, 13).unwrap_or(0), num(14, 16).unwrap_or(0), num(17, 19).unwrap_or(0));
    // days_from_civil
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let mut t = days * 86_400 + hh * 3600 + mm * 60 + ss;
    // Múi giờ "+hh:mm" / "-hh:mm" ở cuối.
    if let Some(p) = s.get(19..).and_then(|r| r.rfind(['+', '-']).map(|i| i + 19)) {
        if let (Some(oh), Some(om)) = (num(p + 1, p + 3), num(p + 4, p + 6)) {
            let off = oh * 3600 + om * 60;
            t -= if &s[p..p + 1] == "+" { off } else { -off };
        }
    }
    t
}

// ---------------------------------------------------------------------------
// Nhập
// ---------------------------------------------------------------------------

/// Đọc các topic trong file `.bcf` / `.bcfzip`.
pub fn import(bytes: &[u8]) -> Result<Vec<Topic>, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let names: Vec<String> = zip.file_names().filter_map(|s| s.ok().map(|s| s.into_owned())).collect();
    let mut read = |name: &str| -> Option<String> {
        let mut f = zip.by_name(name).ok()?;
        let mut s = String::new();
        f.read_to_string(&mut s).ok()?;
        Some(s)
    };
    let mut topics = Vec::new();
    for name in names.iter().filter(|n| n.ends_with("/markup.bcf") || n.ends_with("\\markup.bcf")) {
        let Some(markup) = read(name) else { continue };
        let folder = &name[..name.len() - "markup.bcf".len()];
        let Some((topic_attrs, topic)) = elements(&markup, "Topic").into_iter().next() else { continue };
        let status = attr(&topic_attrs, "TopicStatus").unwrap_or_default().to_lowercase();
        let done = ["closed", "resolved", "done", "fermé", "résolu", "cerrado", "resuelto"].iter().any(|s| status.contains(s));
        let comments = elements(&markup, "Comment")
            .into_iter()
            .filter_map(|(_, inner)| {
                let text = text_of(&inner, "Comment")?;
                Some(api_types::NoteReply {
                    author: text_of(&inner, "Author").unwrap_or_default(),
                    time: text_of(&inner, "Date").map(|d| parse_time(&d)).unwrap_or(0),
                    text,
                })
            })
            .filter(|c| !c.text.trim().is_empty())
            .collect();
        // Góc nhìn: file ghi trong <Viewpoints>, mặc định viewpoint.bcfv.
        let vp_file = elements(&markup, "Viewpoints").into_iter().find_map(|(_, inner)| text_of(&inner, "Viewpoint")).unwrap_or_else(|| "viewpoint.bcfv".into());
        let (guids, camera) = match read(&format!("{folder}{vp_file}")) {
            Some(v) => parse_viewpoint(&v),
            None => (Vec::new(), None),
        };
        topics.push(Topic {
            title: text_of(&topic, "Title").unwrap_or_default(),
            description: text_of(&topic, "Description").unwrap_or_default(),
            done,
            author: text_of(&topic, "CreationAuthor").unwrap_or_default(),
            created: text_of(&topic, "CreationDate").map(|d| parse_time(&d)).unwrap_or(0),
            guids,
            camera,
            comments,
        });
    }
    if topics.is_empty() {
        return Err("không có topic nào (không phải file BCF?)".into());
    }
    Ok(topics)
}

fn parse_viewpoint(v: &str) -> (Vec<String>, Option<Camera>) {
    // Cấu kiện: ưu tiên phần Selection, không có thì lấy mọi Component.
    let sel = elements(v, "Selection").into_iter().next().map(|(_, s)| s);
    let scope = sel.as_deref().unwrap_or(v);
    let mut guids: Vec<String> = Vec::new();
    for (a, _) in elements(scope, "Component") {
        if let Some(g) = attr(&a, "IfcGuid").filter(|g| !g.is_empty() && !guids.contains(g)) {
            guids.push(g);
        }
    }
    let point = |inner: &str, tag: &str| -> Option<Vec3> {
        let p = elements(inner, tag).into_iter().next()?.1;
        let f = |t: &str| text_of(&p, t).and_then(|x| x.trim().parse::<f32>().ok());
        Some(Vec3::new(f("X")?, f("Y")?, f("Z")?))
    };
    let camera = ["PerspectiveCamera", "OrthogonalCamera"].iter().find_map(|tag| {
        let c = elements(v, tag).into_iter().next()?.1;
        Some(Camera {
            eye: point(&c, "CameraViewPoint")?,
            dir: point(&c, "CameraDirection")?,
            fov_deg: text_of(&c, "FieldOfView").and_then(|x| x.trim().parse().ok()).unwrap_or(60.0),
        })
    });
    (guids, camera)
}

/// Các thẻ `<tag …>…</tag>` hoặc `<tag …/>` (không phân biệt tiền tố namespace): (thuộc tính, nội dung).
fn elements(xml: &str, tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = xml[pos..].find('<').map(|i| i + pos) {
        pos = i + 1;
        let rest = &xml[i + 1..];
        let name_end = rest.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(rest.len());
        let name = &rest[..name_end];
        let local = name.rsplit(':').next().unwrap_or(name);
        if local != tag || name.starts_with('/') {
            continue;
        }
        let Some(gt) = rest.find('>') else { break };
        let head = &rest[name_end..gt];
        if head.ends_with('/') {
            out.push((head.trim_end_matches('/').to_owned(), String::new()));
            pos = i + 1 + gt + 1;
            continue;
        }
        let body_start = i + 1 + gt + 1;
        // Thẻ đóng cùng tên (tính cả thẻ lồng cùng tên, ví dụ <Comment> trong <Comment>).
        let close = format!("</{name}>");
        let open = format!("<{name}");
        let mut depth = 1;
        let mut j = body_start;
        let mut end = None;
        while let Some(k) = xml[j..].find('<').map(|k| k + j) {
            if xml[k..].starts_with(&close) {
                depth -= 1;
                if depth == 0 {
                    end = Some(k);
                    break;
                }
                j = k + close.len();
            } else if xml[k..].starts_with(&open) && xml[k + open.len()..].starts_with(|c: char| c.is_whitespace() || c == '>') {
                let self_closing = xml[k..].find('>').is_some_and(|g| xml[k..k + g].ends_with('/'));
                if !self_closing {
                    depth += 1;
                }
                j = k + 1;
            } else {
                j = k + 1;
            }
        }
        let Some(end) = end else { break };
        out.push((head.to_owned(), xml[body_start..end].to_owned()));
        pos = end + close.len();
    }
    out
}

/// Nội dung chữ của thẻ con đầu tiên tên `tag`.
fn text_of(xml: &str, tag: &str) -> Option<String> {
    elements(xml, tag).into_iter().next().map(|(_, s)| unesc(&s))
}

fn attr(head: &str, name: &str) -> Option<String> {
    let mut rest = head;
    while let Some(i) = rest.find(name) {
        let before_ok = i == 0 || rest[..i].ends_with(char::is_whitespace);
        let after = rest[i + name.len()..].trim_start();
        if before_ok {
            if let Some(v) = after.strip_prefix('=') {
                let v = v.trim_start();
                let q = v.chars().next()?;
                if q == '"' || q == '\'' {
                    let end = v[1..].find(q)?;
                    return Some(unesc(&v[1..1 + end]));
                }
            }
        }
        rest = &rest[i + name.len()..];
    }
    None
}

/// Tạo ghi chú từ một topic. `anchor`: điểm chỉ (đã tính từ cấu kiện hoặc camera).
pub fn to_note(t: &Topic, anchor: Vec3, global_id: Option<String>, element_label: Option<String>) -> Note {
    let mut text = t.title.trim().to_owned();
    if !t.description.trim().is_empty() && t.description.trim() != text {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(t.description.trim());
    }
    if text.is_empty() {
        text = "BCF".into();
    }
    let mut n = Note::new(anchor.to_array(), text, global_id, element_label);
    n.status = if t.done { STATUS_DONE.into() } else { STATUS_OPEN.into() };
    n.created = t.created;
    if !t.author.is_empty() {
        n.author = Some(t.author.clone());
    }
    n.replies = t.comments.clone();
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_survive_a_round_trip_through_bcf() {
        let mut a = Note::new([1.0, 2.0, 3.0], "Thiếu bu lông\nKiểm tra lại liên kết <A&B>".into(), Some("2O2Fr$t4X7Zf8NOew3FLOH".into()), Some("Dầm D1".into()));
        a.author = Some("An".into());
        a.created = 1_798_000_000;
        a.replies.push(api_types::NoteReply { author: "Bình".into(), time: 1_798_000_600, text: "Đã sửa".into() });
        let mut b = Note::new([0.0, 0.0, 0.0], "Cột lệch trục".into(), None, None);
        b.status = STATUS_DONE.into();
        let bytes = export(&[a, b], "lot1.ifc", [100.0, 200.0, 0.0], Vec3::new(1.0, 0.0, 0.0), 45.0, 1_798_100_000).unwrap();
        let topics = import(&bytes).unwrap();
        assert_eq!(topics.len(), 2);
        let short = topics.iter().find(|t| t.done).unwrap();
        let long = topics.iter().find(|t| !t.done).unwrap();
        assert_eq!(short.title, "Cột lệch trục");
        assert!(short.done);
        assert_eq!(long.title, "Thiếu bu lông");
        assert_eq!(long.description, "Kiểm tra lại liên kết <A&B>");
        assert_eq!(long.author, "An");
        assert_eq!(long.created, 1_798_000_000);
        assert_eq!(long.guids, vec!["2O2Fr$t4X7Zf8NOew3FLOH".to_owned()]);
        assert_eq!(long.comments.len(), 1);
        assert_eq!(long.comments[0].text, "Đã sửa");
        assert_eq!(long.comments[0].time, 1_798_000_600);
        // Camera lùi 12 m theo hướng nhìn, toạ độ thật (cộng gốc).
        let c = long.camera.as_ref().unwrap();
        assert!((c.eye - Vec3::new(89.0, 202.0, 3.0)).length() < 1e-3);
        assert!((c.dir - Vec3::X).length() < 1e-4);
    }

    #[test]
    fn guids_are_well_formed_and_distinct() {
        let a: Vec<String> = (0..50).map(|i| guid(1_798_000_000, i)).collect();
        for g in &a {
            assert_eq!(g.len(), 36);
            assert_eq!(&g[14..15], "4");
            assert!(!g.starts_with("00000000"));
        }
        let mut b = a.clone();
        b.sort();
        b.dedup();
        assert_eq!(b.len(), a.len());
    }

    #[test]
    fn reads_markup_written_by_other_tools() {
        let markup = r#"<?xml version="1.0" encoding="utf-8"?>
<Markup xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Topic Guid="a" TopicType="Clash" TopicStatus="Resolved">
    <Title>Clash &amp; co</Title>
    <CreationDate>2026-12-27T10:00:00+01:00</CreationDate>
  </Topic>
  <Comment Guid="c1"><Date>2026-12-27T10:05:00Z</Date><Author>x@y</Author><Comment>OK</Comment></Comment>
</Markup>"#;
        let vp = r#"<VisualizationInfo><Components><Selection><Component IfcGuid="G1"/><Component IfcGuid="G2" /></Selection></Components>
<OrthogonalCamera><CameraViewPoint><X>1</X><Y>2</Y><Z>3</Z></CameraViewPoint><CameraDirection><X>0</X><Y>0</Y><Z>-1</Z></CameraDirection><CameraUpVector><X>0</X><Y>1</Y><Z>0</Z></CameraUpVector><ViewToWorldScale>10</ViewToWorldScale></OrthogonalCamera></VisualizationInfo>"#;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default();
        zip.start_file("a/markup.bcf", o).unwrap();
        zip.write_all(markup.as_bytes()).unwrap();
        zip.start_file("a/viewpoint.bcfv", o).unwrap();
        zip.write_all(vp.as_bytes()).unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let t = import(&bytes).unwrap();
        assert_eq!(t[0].title, "Clash & co");
        assert!(t[0].done);
        assert_eq!(t[0].created, parse_time("2026-12-27T09:00:00Z"));
        assert_eq!(t[0].guids, vec!["G1".to_owned(), "G2".to_owned()]);
        assert_eq!(t[0].comments[0].author, "x@y");
        assert_eq!(t[0].camera.as_ref().unwrap().eye, Vec3::new(1.0, 2.0, 3.0));
    }
}
