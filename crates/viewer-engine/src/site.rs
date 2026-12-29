//! Công trường và chia sẻ:
//! - Trạng thái lắp dựng: đánh dấu cấu kiện đã chế tạo / đã giao / đã lắp (lưu trên server theo
//!   GlobalId), tô màu theo trạng thái, xem tiến độ.
//! - Mô phỏng 4D: thanh trượt thời gian theo ngày đánh dấu, xem mô hình qua từng giai đoạn.
//! - Bảng thuộc tính / khối lượng: tính trong trình duyệt khi mở file rồi gửi lên NAS để script
//!   (Python, Excel) đọc qua API, NAS không phải đọc IFC.
//! - Link xem chỉ đọc có hạn dùng và token API (giao diện).

use std::collections::{HashMap, HashSet};
use std::io::Write;

use api_types::{ApiToken, CreatedApiToken, DataEntry, ErectionMark, Role, SetErection, ShareLink, Stage};
use egui::{Color32, RichText};
use ifc_core::ElementIndex;

use crate::app::ViewerApp;
use crate::colorby::Legend;
use crate::i18n::tr;
use crate::scene::{Overlay, Scene};

/// Màu theo giai đoạn: chưa có trạng thái, đã chế tạo, đã giao, đã lắp.
pub const NONE_COLOR: [u8; 3] = [200, 200, 200];
/// Màu mặc định của đã chế tạo, đã giao, đã lắp (người dùng đổi được trong tab Công trường).
pub const DEFAULT_STAGE_COLORS: [[u8; 3]; 3] = [[240, 170, 30], [40, 120, 220], [60, 170, 90]];

/// Độ trong suốt (%) của cấu kiện chưa tới giai đoạn nào trong mô phỏng 4D.
const FUTURE_GHOST: u8 = 88;

// ---------------------------------------------------------------------------
// Ngày
// ---------------------------------------------------------------------------

/// Số ngày kể từ 1970-01-01 của ngày `YYYY-MM-DD`.
pub fn day_number(d: &str) -> Option<i64> {
    if !api_types::valid_date(d) {
        return None;
    }
    let (y, m, dd): (i64, i64, i64) = (d[0..4].parse().ok()?, d[5..7].parse().ok()?, d[8..10].parse().ok()?);
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Ngày `YYYY-MM-DD` của số ngày `days`.
pub fn date_of(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Hôm nay (giờ của máy).
pub fn today() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let d = js_sys::Date::new_0();
        format!("{:04}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        date_of(crate::bcf::now().div_euclid(86_400))
    }
}

/// Ngày dạng hiện cho người dùng (dd/mm/yyyy).
pub fn show_date(d: &str) -> String {
    if api_types::valid_date(d) { format!("{}/{}/{}", &d[8..10], &d[5..7], &d[0..4]) } else { d.to_owned() }
}

// ---------------------------------------------------------------------------
// Trạng thái
// ---------------------------------------------------------------------------

/// Ngày (số ngày) đạt từng giai đoạn của một cấu kiện.
type Days = [Option<i64>; 3];

/// Áp một lệnh đánh dấu lên danh sách trạng thái (giống server làm).
fn apply_set(marks: &mut HashMap<String, ErectionMark>, op: &SetErection) {
    for g in &op.gids {
        let m = marks.entry(g.clone()).or_insert_with(|| ErectionMark { gid: g.clone(), ..Default::default() });
        api_types::apply_erection(m, op.stage, op.date.as_deref());
    }
    marks.retain(|_, m| m.fab.is_some() || m.del.is_some() || m.ere.is_some());
}

fn stage_at(d: &Days, at: Option<i64>) -> Option<Stage> {
    Stage::ALL.into_iter().rev().find(|s| d[*s as usize].is_some_and(|x| at.is_none_or(|t| x <= t)))
}

pub struct SiteState {
    /// Dự án của dữ liệu đang giữ (0: chưa tải).
    pub project: i64,
    pub marks: HashMap<String, ErectionMark>,
    pub loading: bool,
    /// Dữ liệu đang giữ lấy từ server (true) hay từ kho trong máy lúc offline (false).
    online: bool,
    /// Có mạng lại: các đánh dấu làm lúc offline đang gửi lần lượt (đầu hàng: đang gửi).
    flush: std::collections::VecDeque<SetErection>,
    /// Ngày dùng khi đánh dấu.
    pub date: String,
    /// Tô màu theo trạng thái.
    pub show_status: bool,
    /// Màu của từng giai đoạn (theo `Stage as usize`).
    pub colors: [[u8; 3]; 3],
    /// Cửa sổ chia sẻ view đang mở: (id view trên server, tên view).
    pub share_view: Option<(i64, String)>,
    /// Mô phỏng 4D.
    pub sim: bool,
    pub sim_day: i64,
    pub playing: bool,
    next_step: f64,
    /// 4D: ẩn hẳn cấu kiện chưa tới giai đoạn nào (ngược lại: làm mờ).
    pub hide_future: bool,
    /// Tăng mỗi khi `marks` đổi.
    rev: u64,
    /// (rev, dấu hiệu cảnh) → trạng thái từng cấu kiện có hình.
    resolved: Option<((u64, usize), Vec<(ElementIndex, Days)>)>,
    /// Cấu hình đã áp lên lớp tạm của cảnh.
    applied: Option<(u64, usize, bool, bool, i64, bool, [[u8; 3]; 3])>,
    /// Lớp tạm của cảnh đang là của công cụ này (không phải của So sánh).
    owns_overlay: bool,
    pub legend: Option<Legend>,
    // Bảng thuộc tính
    pub data_index: Option<(i64, Vec<DataEntry>)>,
    tables_done: HashSet<String>,
    // Link chia sẻ
    pub shares: Option<(i64, Vec<ShareLink>)>,
    shares_asked: i64,
    pub share_label: String,
    pub share_days: u32,
    // Token API
    pub tokens: Option<Vec<ApiToken>>,
    pub token_name: String,
    pub created_token: Option<CreatedApiToken>,
}

impl Default for SiteState {
    fn default() -> Self {
        Self {
            project: 0,
            marks: HashMap::new(),
            loading: false,
            online: false,
            flush: Default::default(),
            date: today(),
            show_status: false,
            colors: DEFAULT_STAGE_COLORS,
            share_view: None,
            sim: false,
            sim_day: 0,
            playing: false,
            next_step: 0.0,
            hide_future: false,
            rev: 0,
            resolved: None,
            applied: None,
            owns_overlay: false,
            legend: None,
            data_index: None,
            tables_done: HashSet::new(),
            shares: None,
            shares_asked: 0,
            share_label: String::new(),
            share_days: 7,
            tokens: None,
            token_name: String::new(),
            created_token: None,
        }
    }
}

fn scene_stamp(s: &Scene) -> usize {
    s.model.elements.len() * 31 + s.model.property_sets.len()
}

impl SiteState {
    pub fn set_marks(&mut self, project: i64, items: Vec<ErectionMark>) {
        self.project = project;
        self.marks = items.into_iter().map(|m| (m.gid.clone(), m)).collect();
        self.rev += 1;
        self.loading = false;
    }

    /// Trạng thái của từng cấu kiện có hình: của chính nó, không có thì của cụm / cha gần nhất.
    fn resolve(&mut self, scene: &Scene) -> &[(ElementIndex, Days)] {
        let key = (self.rev, scene_stamp(scene));
        if self.resolved.as_ref().is_none_or(|(k, _)| *k != key) {
            let m = &scene.model;
            let days = |mk: &ErectionMark| -> Days { Stage::ALL.map(|s| mk.date(s).and_then(day_number)) };
            let mut out = Vec::new();
            for e in 0..m.elements.len() as ElementIndex {
                if !m.element(e).has_geometry {
                    continue;
                }
                let mut cur = Some(e);
                let mut found = [None; 3];
                while let Some(c) = cur {
                    let el = m.element(c);
                    if let Some(mk) = self.marks.get(&el.global_id) {
                        found = days(mk);
                        break;
                    }
                    if el.is_spatial {
                        break;
                    }
                    cur = el.parent;
                }
                out.push((e, found));
            }
            self.resolved = Some((key, out));
        }
        &self.resolved.as_ref().unwrap().1
    }

    /// Số cấu kiện theo giai đoạn tới ngày `at`: [chưa, chế tạo, giao, lắp].
    pub fn counts(&mut self, scene: &Scene, at: Option<i64>) -> [usize; 4] {
        let mut c = [0; 4];
        for (_, d) in self.resolve(scene) {
            match stage_at(d, at) {
                None => c[0] += 1,
                Some(s) => c[s as usize + 1] += 1,
            }
        }
        c
    }

    pub fn with_colors(colors: [[u8; 3]; 3]) -> Self {
        Self { colors, ..Default::default() }
    }

    /// Màu của giai đoạn `s`.
    pub fn color(&self, s: Stage) -> [u8; 3] {
        self.colors[s as usize]
    }

    /// Khoảng ngày có đánh dấu (để chạy 4D).
    pub fn day_range(&self) -> Option<(i64, i64)> {
        let days = self.marks.values().flat_map(|m| Stage::ALL.map(|s| m.date(s).and_then(day_number))).flatten();
        days.fold(None, |acc, d| Some(acc.map_or((d, d), |(a, b): (i64, i64)| (a.min(d), b.max(d)))))
    }

    fn overlay(&mut self, scene: &Scene) -> (Overlay, [usize; 4]) {
        let (sim, at, hide) = (self.sim, self.sim.then_some(self.sim_day), self.hide_future);
        let mut o = Overlay::default();
        let mut c = [0; 4];
        let colors = self.colors;
        for &(e, d) in self.resolve(scene) {
            match stage_at(&d, at) {
                None => {
                    c[0] += 1;
                    if sim {
                        if hide {
                            o.hidden.insert(e);
                        } else {
                            // Lớp tạm chỉ áp độ trong suốt cho phần tử có màu trong lớp.
                            o.colors.insert(e, NONE_COLOR);
                            o.ghost.insert(e, FUTURE_GHOST);
                        }
                    } else {
                        o.colors.insert(e, NONE_COLOR);
                    }
                }
                Some(s) => {
                    c[s as usize + 1] += 1;
                    o.colors.insert(e, colors[s as usize]);
                }
            }
        }
        (o, c)
    }
}

// ---------------------------------------------------------------------------
// Mỗi khung hình
// ---------------------------------------------------------------------------

impl ViewerApp {
    /// Dự án server đang mở (đăng nhập hoặc link chia sẻ), không offline.
    fn site_project(&self) -> Option<i64> {
        let s = &self.server;
        (s.settings.accounts && s.in_project && s.me.is_some() && !s.offline && s.local_project.is_none()).then_some(s.settings.project)
    }

    /// Dự án server đang mở khi offline (bản desktop có kho trong máy): trạng thái lắp dựng lấy
    /// từ kho, đánh dấu được xếp hàng chờ gửi.
    fn site_offline_project(&self) -> Option<i64> {
        let s = &self.server;
        (s.settings.accounts && s.in_project && s.me.is_some() && s.offline && s.local_project.is_none() && self.store.enabled())
            .then_some(s.settings.project)
    }

    /// Dự án có trạng thái lắp dựng để xem / đánh dấu (có mạng hoặc offline).
    fn erection_project(&self) -> Option<i64> {
        self.site_project().or_else(|| self.site_offline_project())
    }

    /// Được đánh dấu trạng thái lắp dựng: người Sửa trở lên.
    pub(crate) fn can_mark_site(&self) -> bool {
        self.erection_project().is_some() && !self.server.is_guest() && self.server.role().is_some_and(|r| r >= Role::Editor)
    }

    pub(crate) fn site_tick(&mut self, ctx: &egui::Context) {
        let online = self.site_project();
        if let Some(p) = online.or_else(|| self.site_offline_project()) {
            let changed = self.site.project != p || self.site.online != online.is_some();
            if changed && !self.site.loading {
                self.site.marks.clear();
                self.site.rev += 1;
                self.site.project = p;
                self.site.online = online.is_some();
                self.site.data_index = None;
                self.site.flush.clear();
                if online.is_some() {
                    self.site.loading = true;
                    // Có mạng (lại): gửi lần lượt các đánh dấu làm lúc offline, xong mới có danh sách
                    // đầy đủ từ server; không có gì chờ thì tải luôn.
                    let pending = self.store.erection_outbox(&self.server.settings.base_url, p);
                    if pending.is_empty() {
                        self.io.get_erection(&self.server.settings, p);
                    } else {
                        self.site.flush = pending.into();
                        self.send_next_erection(p);
                    }
                    if !self.server.is_guest() {
                        self.io.data_index(&self.server.settings, p);
                    }
                } else {
                    // Offline: bản server gần nhất + các đánh dấu chưa gửi.
                    let base = self.server.settings.base_url.clone();
                    let mut marks: HashMap<String, ErectionMark> =
                        self.store.erection_cache(&base, p).into_iter().map(|m| (m.gid.clone(), m)).collect();
                    for op in self.store.erection_outbox(&base, p) {
                        apply_set(&mut marks, &op);
                    }
                    self.site.set_marks(p, marks.into_values().collect());
                }
            }
        }
        // 4D đang chạy: mỗi bước một ngày (hoặc nhiều ngày khi khoảng dài), chạy hết trong ~12 s.
        if self.site.sim && self.site.playing {
            let now = ctx.input(|i| i.time);
            if let Some((a, b)) = self.site.day_range() {
                if now >= self.site.next_step {
                    let step = ((b - a) / 120).max(1);
                    self.site.next_step = now + 0.1;
                    if self.site.sim_day >= b {
                        self.site.playing = false;
                    } else {
                        self.site.sim_day = (self.site.sim_day + step).min(b);
                    }
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            } else {
                self.site.playing = false;
            }
        }
        self.apply_site_overlay();
        self.tables_tick();
    }

    /// Đặt / bỏ lớp tô màu theo trạng thái (hoặc 4D) trên cảnh.
    fn apply_site_overlay(&mut self) {
        let Some(scene) = self.scene.as_mut() else {
            self.site.applied = None;
            self.site.owns_overlay = false;
            return;
        };
        let want = (self.site.show_status || self.site.sim) && self.compare.is_none();
        if !want {
            if self.site.owns_overlay {
                scene.overlay = None;
                scene.touch();
                self.site.owns_overlay = false;
            }
            self.site.applied = None;
            self.site.legend = None;
            return;
        }
        let key = (self.site.rev, scene_stamp(scene), self.site.show_status, self.site.sim, self.site.sim_day, self.site.hide_future, self.site.colors);
        if self.site.applied == Some(key) && self.site.owns_overlay {
            return;
        }
        let (o, c) = self.site.overlay(scene);
        scene.overlay = Some(o);
        scene.touch();
        self.site.owns_overlay = true;
        self.site.applied = Some(key);
        let mut rows = Vec::new();
        for s in Stage::ALL.into_iter().rev() {
            rows.push((tr(s.label()).to_owned(), self.site.color(s), c[s as usize + 1]));
        }
        let none_label = if self.site.sim { tr("Chưa bắt đầu (mờ)") } else { tr("Chưa có trạng thái") };
        rows.push((none_label.to_owned(), NONE_COLOR, c[0]));
        let title = if self.site.sim {
            trf!("Tiến độ ngày {}", show_date(&date_of(self.site.sim_day)))
        } else {
            tr("Trạng thái lắp dựng").to_owned()
        };
        self.site.legend = Some(Legend { title, rows, ramp: None });
    }

    /// Gửi đánh dấu kế tiếp của hàng chờ offline (đầu hàng).
    fn send_next_erection(&mut self, project: i64) {
        if let Some(op) = self.site.flush.front() {
            self.io.set_erection(&self.server.settings, project, op);
        }
    }

    pub(crate) fn on_erection(&mut self, project: i64, r: Result<api_types::ErectionList, String>) {
        let base = self.server.settings.base_url.clone();
        if !self.site.flush.is_empty() && project == self.site.project {
            match &r {
                Ok(_) => {
                    // Đầu hàng đã lên server: bỏ khỏi hàng chờ (cả trong kho), gửi cái kế tiếp.
                    self.site.flush.pop_front();
                    let rest: Vec<SetErection> = self.site.flush.iter().cloned().collect();
                    self.store.save_erection_outbox(&base, project, &rest);
                    if !self.site.flush.is_empty() {
                        self.send_next_erection(project);
                        return;
                    }
                    self.notify(tr("Đã gửi lên server các đánh dấu lắp dựng làm lúc offline"), false);
                }
                Err(e) => {
                    // Giữ phần chưa gửi trong kho, thử lại khi kết nối lại.
                    self.site.flush.clear();
                    self.site.loading = false;
                    self.notify(trf!("Chưa gửi được đánh dấu lắp dựng làm lúc offline: {e}"; e = e), true);
                    return;
                }
            }
        }
        match r {
            Ok(list) if project == self.site.project || self.site.project == 0 => {
                self.store.save_erection_cache(&base, project, &list.items);
                self.site.set_marks(project, list.items);
            }
            Ok(_) => {}
            Err(e) => {
                self.site.loading = false;
                self.notify(trf!("Không tải được trạng thái lắp dựng: {e}"; e = e), true);
            }
        }
    }

    /// Đánh dấu các phần tử `elements` (theo GlobalId) đạt giai đoạn `stage` vào ngày đang chọn
    /// (`None`: bỏ trạng thái).
    pub(crate) fn mark_site(&mut self, elements: &[ElementIndex], stage: Option<Stage>) {
        let Some(project) = self.erection_project() else { return };
        let Some(scene) = &self.scene else { return };
        if !api_types::valid_date(&self.site.date) {
            self.notify(tr("Ngày không hợp lệ (YYYY-MM-DD)").to_owned(), true);
            return;
        }
        let gids: Vec<String> = elements.iter().map(|&e| scene.model.element(e).global_id.clone()).filter(|g| !g.is_empty()).collect();
        if gids.is_empty() {
            return;
        }
        let n = gids.len();
        // Áp ngay trong máy cho thấy kết quả tức thì; server trả về danh sách đầy đủ sau.
        for g in &gids {
            let m = self.site.marks.entry(g.clone()).or_insert_with(|| ErectionMark { gid: g.clone(), ..Default::default() });
            api_types::apply_erection(m, stage, stage.map(|_| self.site.date.as_str()));
        }
        self.site.marks.retain(|_, m| m.fab.is_some() || m.del.is_some() || m.ere.is_some());
        self.site.rev += 1;
        let body = SetErection { gids, stage, date: stage.map(|_| self.site.date.clone()) };
        let what = stage.map(|s| tr(s.label()).to_owned()).unwrap_or_else(|| tr("không có trạng thái").to_owned());
        if self.site.online {
            self.io.set_erection(&self.server.settings, project, &body);
            self.notify(trf!("{n} cấu kiện: {what}"; n = n, what = what), false);
        } else {
            // Offline: giữ trong máy, gửi lên server khi có mạng lại.
            let base = self.server.settings.base_url.clone();
            let mut ops = self.store.erection_outbox(&base, project);
            ops.push(body);
            self.store.save_erection_outbox(&base, project, &ops);
            self.notify(trf!("{n} cấu kiện: {what} (offline: sẽ gửi lên server khi có mạng)"; n = n, what = what), false);
        }
    }

    /// Phần tử đang chọn (gốc lựa chọn: ở chế độ Assembly là các cụm).
    pub(crate) fn selection_roots(&self) -> Vec<ElementIndex> {
        let Some(scene) = &self.scene else { return Vec::new() };
        let mut v: Vec<ElementIndex> = scene.selected.into_iter().chain(scene.multi.iter().copied()).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Dòng chữ mờ tự xuống dòng (bảng trái mặc định cắt dòng dài bằng "…").
fn hint(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
}

// ---------------------------------------------------------------------------
// Tab "Công trường"
// ---------------------------------------------------------------------------

pub fn site_tab(app: &mut ViewerApp, ui: &mut egui::Ui) {
    if app.scene.is_none() {
        ui.add_space(8.0);
        hint(ui, tr("Mở một mô hình để theo dõi lắp dựng."));
        return;
    }
    if app.erection_project().is_none() {
        ui.add_space(8.0);
        hint(ui, tr("Trạng thái lắp dựng lưu trên server theo dự án: hãy mở mô hình trong một dự án (cần kết nối mạng)."));
        return;
    }
    if app.site.loading {
        ui.horizontal(|ui| {
            ui.spinner();
            hint(ui, tr("Đang tải trạng thái lắp dựng…"));
        });
    }
    egui::ScrollArea::vertical().id_salt("site-tab").show(ui, |ui| {
        progress_ui(app, ui);
        ui.add_space(6.0);
        if app.can_mark_site() {
            mark_ui(app, ui);
            ui.add_space(6.0);
        }
        sim_ui(app, ui);
    });
}

fn progress_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let Some(scene) = &app.scene else { return };
    let at = app.site.sim.then_some(app.site.sim_day);
    let c = app.site.counts(scene, at);
    let total: usize = c.iter().sum();
    ui.label(RichText::new(tr("Tiến độ")).strong());
    if total == 0 {
        hint(ui, tr("Mô hình không có cấu kiện có hình."));
        return;
    }
    let pct = |n: usize| n as f32 / total as f32;
    for s in Stage::ALL.into_iter().rev() {
        // Đã lắp ⊂ đã giao ⊂ đã chế tạo: đếm dồn.
        let n: usize = (s as usize + 1..4).map(|i| c[i]).sum();
        let col = app.site.color(s);
        let col = Color32::from_rgb(col[0], col[1], col[2]);
        ui.horizontal(|ui| {
            // Ô màu trước tên: bấm để chọn màu của giai đoạn.
            // Cùng bảng màu với "Màu và trong suốt" của cấu kiện.
            let cur = app.site.colors[s as usize];
            let (rect, r) = ui.allocate_exact_size(egui::vec2(26.0, 18.0), egui::Sense::click());
            let p = ui.painter();
            p.rect_filled(rect, 4.0, Color32::from_rgb(cur[0], cur[1], cur[2]));
            if r.hovered() {
                p.rect_stroke(rect, 4.0, egui::Stroke::new(1.5, Color32::from_gray(90)), egui::StrokeKind::Outside);
            }
            let r = r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tr("Chọn màu"));
            egui::Popup::from_toggle_button_response(&r)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.set_width(250.0);
                    if let Some(c) = crate::directory::color_palette(ui, Some(cur)) {
                        app.site.colors[s as usize] = c;
                        app.prefs.stage_colors = app.site.colors;
                    }
                });
            if app.site.colors[s as usize] != DEFAULT_STAGE_COLORS[s as usize]
                && ui.small_button(crate::icons::rich("↺")).on_hover_text(tr("Về màu mặc định")).clicked()
            {
                app.site.colors[s as usize] = DEFAULT_STAGE_COLORS[s as usize];
                app.prefs.stage_colors = app.site.colors;
            }
            ui.label(tr(s.label()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{n} / {total} · {:.0} %", pct(n) * 100.0)).small());
            });
        });
        // Thanh tiến độ vẽ tay (ProgressBar của egui vẽ một chấm tròn khi bằng 0).
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 8.0), egui::Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 4.0, ui.visuals().extreme_bg_color);
        if n > 0 {
            let w = (r.width() * pct(n)).max(8.0);
            p.rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(w, r.height())), 4.0, col);
        }
        ui.add_space(2.0);
    }
    ui.horizontal_wrapped(|ui| {
        let mut on = app.site.show_status;
        if ui.checkbox(&mut on, tr("🎨 Tô màu theo trạng thái")).changed() {
            app.site.show_status = on;
        }
        if ui.small_button(crate::icons::rich("↻")).on_hover_text(tr("Tải lại trạng thái từ server")).clicked() {
            if let Some(p) = app.site_project() {
                app.io.get_erection(&app.server.settings, p);
            }
        }
    });
    if c[0] > 0 && !app.site.sim {
        let none: Vec<ElementIndex> = {
            let scene = app.scene.as_ref().unwrap();
            app.site.resolve(scene).iter().filter(|(_, d)| d.iter().all(Option::is_none)).map(|(e, _)| *e).collect()
        };
        if ui.small_button(trf!("👆 Chọn {} cấu kiện chưa có trạng thái", none.len())).clicked() {
            if let Some(scene) = &mut app.scene {
                scene.select_many(none, false);
                scene.touch();
            }
        }
    }
}

fn mark_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    ui.separator();
    ui.label(RichText::new(tr("Đánh dấu cấu kiện đang chọn")).strong());
    let roots = app.selection_roots();
    if roots.is_empty() {
        hint(ui, tr("Chọn cấu kiện trên mô hình (bấm, Ctrl + bấm hoặc quét vùng), hoặc chọn cả cụm ở chế độ Assembly."));
        return;
    }
    ui.weak(trf!("{} mục đang chọn", roots.len()));
    ui.horizontal(|ui| {
        ui.label(tr("Ngày:"));
        let ok = api_types::valid_date(&app.site.date);
        let mut edit = egui::TextEdit::singleline(&mut app.site.date).desired_width(112.0).hint_text("YYYY-MM-DD");
        if !ok {
            edit = edit.text_color(Color32::from_rgb(220, 60, 60));
        }
        ui.add(edit);
        if ui.small_button(tr("Hôm nay")).clicked() {
            app.site.date = today();
        }
        if let Some(d) = day_number(&app.site.date) {
            if ui.small_button("−1").clicked() {
                app.site.date = date_of(d - 1);
            }
            if ui.small_button("+1").clicked() {
                app.site.date = date_of(d + 1);
            }
        }
    });
    let mut chosen = None;
    ui.horizontal_wrapped(|ui| {
        for s in Stage::ALL {
            let col = app.site.color(s);
            let b = egui::Button::new(RichText::new(tr(s.label())).color(Color32::WHITE)).fill(Color32::from_rgb(col[0], col[1], col[2]));
            if ui.add(b).clicked() {
                chosen = Some(Some(s));
            }
        }
        if ui.button(tr("Bỏ trạng thái")).clicked() {
            chosen = Some(None);
        }
    });
    if let Some(stage) = chosen {
        app.mark_site(&roots, stage);
    }
    hint(ui, tr("Đánh dấu giai đoạn sau thì các giai đoạn trước còn trống lấy cùng ngày. Cụm (assembly) được đánh dấu thì các chi tiết bên trong theo cụm."));
}

fn sim_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    ui.separator();
    ui.label(RichText::new(tr("Mô phỏng tiến độ (4D)")).strong());
    let Some((a, b)) = app.site.day_range() else {
        hint(ui, tr("Chưa có ngày nào: đánh dấu cấu kiện đã chế tạo / đã giao / đã lắp để xem tiến độ theo thời gian."));
        app.site.sim = false;
        return;
    };
    let mut on = app.site.sim;
    if ui.checkbox(&mut on, tr("Bật mô phỏng")).changed() {
        app.site.sim = on;
        app.site.playing = false;
        if on && !(a..=b).contains(&app.site.sim_day) {
            app.site.sim_day = b;
        }
    }
    if !app.site.sim {
        ui.weak(trf!("Từ {} đến {}", show_date(&date_of(a)), show_date(&date_of(b))));
        return;
    }
    // Lùi một ngày trước ngày đầu để thấy mô hình lúc chưa bắt đầu.
    let (lo, hi) = (a - 1, b);
    app.site.sim_day = app.site.sim_day.clamp(lo, hi);
    ui.horizontal(|ui| {
        let play = if app.site.playing { "⏸" } else { "▶" };
        if ui.button(crate::icons::rich(play)).on_hover_text(tr("Chạy / dừng")).clicked() {
            if !app.site.playing && app.site.sim_day >= hi {
                app.site.sim_day = lo;
            }
            app.site.playing = !app.site.playing;
        }
        if ui.small_button("⏮").on_hover_text(tr("Về đầu")).clicked() {
            app.site.sim_day = lo;
            app.site.playing = false;
        }
        if ui.small_button("⏭").on_hover_text(tr("Tới cuối")).clicked() {
            app.site.sim_day = hi;
            app.site.playing = false;
        }
        ui.label(RichText::new(show_date(&date_of(app.site.sim_day))).strong());
    });
    let w = ui.available_width();
    ui.spacing_mut().slider_width = (w - 20.0).max(80.0);
    let slider = egui::Slider::new(&mut app.site.sim_day, lo..=hi).show_value(false);
    if ui.add(slider).changed() {
        app.site.playing = false;
    }
    ui.horizontal(|ui| {
        ui.weak(show_date(&date_of(lo)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.weak(show_date(&date_of(hi))));
    });
    ui.checkbox(&mut app.site.hide_future, tr("Ẩn cấu kiện chưa bắt đầu (thay vì làm mờ)"));
}

// ---------------------------------------------------------------------------
// Link chia sẻ (tab Dự án, người Quản lý)
// ---------------------------------------------------------------------------

pub fn shares_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let Some(project) = app.site_project() else { return };
    if app.server.is_guest() || app.server.role() != Some(Role::Manager) {
        return;
    }
    egui::CollapsingHeader::new(crate::icons::rich(tr("🔗 Link xem chỉ đọc"))).id_salt("share-links").show(ui, |ui| {
        if app.site.shares_asked != project {
            app.site.shares_asked = project;
            app.io.list_shares(&app.server.settings, project);
        }
        hint(ui, tr("Gửi cho chủ đầu tư, kiến trúc sư… xem mô hình, view và ghi chú của dự án mà không cần tài khoản. Không sửa được gì, hết hạn thì link thôi dùng được."));
        let links = app.site.shares.as_ref().filter(|(p, _)| *p == project).map(|(_, l)| l.clone()).unwrap_or_default();
        let base = app.server.settings.base_url.trim_end_matches('/').to_owned();
        let now = crate::bcf::now();
        for l in &links {
            ui.horizontal(|ui| {
                let label = if l.label.is_empty() { tr("(không tên)").to_owned() } else { l.label.clone() };
                ui.label(label);
                let left = ((l.expires - now) as f64 / 86_400.0).ceil().max(0.0);
                ui.weak(trf!("còn {} ngày", left));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(crate::icons::rich("🗑")).on_hover_text(tr("Thu hồi link")).clicked() {
                        app.io.delete_share(&app.server.settings, project, &l.token);
                    }
                    if ui.small_button(crate::icons::rich(tr("📋 Chép link"))).clicked() {
                        ui.ctx().copy_text(format!("{base}/?{}={}", api_types::SHARE_QUERY, l.token));
                        app.notify(tr("Đã chép link vào bộ nhớ tạm").to_owned(), false);
                    }
                });
            });
        }
        if links.is_empty() {
            hint(ui, tr("Chưa có link nào."));
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut app.site.share_label).desired_width(140.0).hint_text(tr("Gửi cho ai (tuỳ chọn)")));
            egui::ComboBox::from_id_salt("share-days").selected_text(trf!("{} ngày", app.site.share_days)).show_ui(ui, |ui| {
                for d in [1u32, 7, 30, 90, 365] {
                    ui.selectable_value(&mut app.site.share_days, d, trf!("{} ngày", d));
                }
            });
            if ui.button(crate::icons::rich(tr("➕ Tạo link"))).clicked() {
                let label = std::mem::take(&mut app.site.share_label);
                app.io.create_share(&app.server.settings, project, &label, app.site.share_days);
            }
        });
    });
}

/// Cửa sổ "Chia sẻ view": link xem chỉ đọc của dự án, mở thẳng view đã chọn.
pub fn share_view_window(app: &mut ViewerApp, ctx: &egui::Context) {
    let Some((view_id, name)) = app.site.share_view.clone() else { return };
    let Some(project) = app.site_project() else {
        app.site.share_view = None;
        return;
    };
    if app.site.shares_asked != project {
        app.site.shares_asked = project;
        app.io.list_shares(&app.server.settings, project);
    }
    let mut open = true;
    egui::Window::new(crate::icons::rich(tr("🔗 Chia sẻ view")))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(&name).strong());
            hint(ui, tr("Người nhận mở link là vào thẳng view này, không cần tài khoản. Link xem chỉ đọc cả dự án (mô hình, view, ghi chú), không sửa được gì; hết hạn thì thôi dùng được."));
            let links = app.site.shares.as_ref().filter(|(p, _)| *p == project).map(|(_, l)| l.clone()).unwrap_or_default();
            let base = app.server.settings.base_url.trim_end_matches('/').to_owned();
            let now = crate::bcf::now();
            for l in links.iter().filter(|l| l.expires > now) {
                ui.horizontal(|ui| {
                    let label = if l.label.is_empty() { tr("(không tên)").to_owned() } else { l.label.clone() };
                    ui.label(label);
                    let left = ((l.expires - now) as f64 / 86_400.0).ceil().max(0.0);
                    ui.weak(trf!("còn {} ngày", left));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(crate::icons::rich(tr("📋 Chép link view"))).clicked() {
                            ui.ctx().copy_text(format!("{base}/?{}={}&view={view_id}", api_types::SHARE_QUERY, l.token));
                            app.notify(tr("Đã chép link vào bộ nhớ tạm").to_owned(), false);
                        }
                    });
                });
            }
            if links.iter().all(|l| l.expires <= now) {
                hint(ui, tr("Chưa có link nào: tạo một link bên dưới."));
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut app.site.share_label).desired_width(140.0).hint_text(tr("Gửi cho ai (tuỳ chọn)")));
                egui::ComboBox::from_id_salt("share-view-days").selected_text(trf!("{} ngày", app.site.share_days)).show_ui(ui, |ui| {
                    for d in [1u32, 7, 30, 90, 365] {
                        ui.selectable_value(&mut app.site.share_days, d, trf!("{} ngày", d));
                    }
                });
                if ui.button(crate::icons::rich(tr("➕ Tạo link"))).clicked() {
                    let label = std::mem::take(&mut app.site.share_label);
                    app.io.create_share(&app.server.settings, project, &label, app.site.share_days);
                }
            });
        });
    if !open {
        app.site.share_view = None;
    }
}

// ---------------------------------------------------------------------------
// Token API (cửa sổ Tài khoản)
// ---------------------------------------------------------------------------

pub fn tokens_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    if !app.server.settings.accounts || app.server.is_guest() || app.server.offline || app.server.me.is_none() {
        return;
    }
    ui.separator();
    ui.label(RichText::new(tr("🔑 Token API (script)")).strong());
    hint(ui, tr("Cho Python, Excel (Power Query)… đọc danh sách file, thuộc tính và khối lượng của các dự án bạn xem được. Token chỉ đọc, không sửa được gì."));
    if app.site.tokens.is_none() {
        app.site.tokens = Some(Vec::new());
        app.io.list_tokens(&app.server.settings);
    }
    if let Some(t) = app.site.created_token.clone() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(RichText::new(tr("Token mới (chỉ hiện lần này, hãy chép lại ngay):")).strong());
            ui.horizontal(|ui| {
                ui.monospace(&t.token);
                if ui.small_button(crate::icons::rich("📋")).on_hover_text(tr("Chép")).clicked() {
                    ui.ctx().copy_text(t.token.clone());
                }
            });
            let base = app.server.settings.base_url.trim_end_matches('/');
            hint(ui, tr("Ví dụ:"));
            ui.monospace(format!("curl -H \"Authorization: Bearer <token>\" {base}/api/projects"));
            if ui.small_button(tr("Đã chép, ẩn đi")).clicked() {
                app.site.created_token = None;
            }
        });
    }
    let list = app.site.tokens.clone().unwrap_or_default();
    for t in &list {
        ui.horizontal(|ui| {
            ui.label(&t.name);
            let used = t.last_used.map(crate::shared::format_time).unwrap_or_else(|| tr("chưa dùng").to_owned());
            ui.weak(trf!("dùng lần cuối: {}", used));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(crate::icons::rich("🗑")).on_hover_text(tr("Xoá token")).clicked() {
                    app.io.delete_token(&app.server.settings, t.id);
                }
            });
        });
    }
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut app.site.token_name).desired_width(160.0).hint_text(tr("Tên token (vd. Excel)")));
        let ok = !app.site.token_name.trim().is_empty();
        if ui.add_enabled(ok, egui::Button::new(crate::icons::rich(tr("➕ Tạo token")))).clicked() {
            let name = std::mem::take(&mut app.site.token_name);
            app.io.create_token(&app.server.settings, name.trim());
        }
    });
}

// ---------------------------------------------------------------------------
// Bảng thuộc tính / khối lượng gửi lên server
// ---------------------------------------------------------------------------

/// Tên cột cố định (tiếng Anh, ổn định cho script).
const BASE: [&str; 16] = [
    "GlobalId", "ExpressId", "IfcType", "Name", "Description", "ObjectType", "Tag", "Type", "Storey", "Parent", "Profile", "Material",
    "Length_m", "Volume_m3", "Weight_kg", "Erection",
];
/// Số cột Pset tối đa.
const MAX_PROPS: usize = 600;

fn cell_value(c: &ifc_core::table::Cell) -> serde_json::Value {
    use ifc_core::table::Cell;
    match c {
        Cell::Empty => serde_json::Value::Null,
        Cell::Text(t) => serde_json::Value::String(t.clone()),
        // Số nguyên (Express ID, số lượng…) ghi không có ".0".
        Cell::Number(n) if n.fract() == 0.0 && n.abs() < 1e15 => serde_json::Value::from(*n as i64),
        Cell::Number(n) => serde_json::Number::from_f64(*n).map(serde_json::Value::Number).unwrap_or(serde_json::Value::Null),
        Cell::Bool(b) => serde_json::Value::Bool(*b),
    }
}

fn num(v: Option<f64>, digits: i32) -> serde_json::Value {
    let p = 10f64.powi(digits);
    v.and_then(|x| serde_json::Number::from_f64((x * p).round() / p)).map(serde_json::Value::Number).unwrap_or(serde_json::Value::Null)
}

/// Bảng của các phần tử `range` (một file trong mô hình chung): cột cố định rồi các cột Pset.
pub fn build_table(scene: &Scene, range: std::ops::Range<u32>, marks: &HashMap<String, ErectionMark>) -> (Vec<String>, Vec<Vec<serde_json::Value>>) {
    use ifc_core::table::{Attribute, Column};
    let m = &scene.model;
    let elements: Vec<ElementIndex> = range.filter(|&e| !m.element(e).is_spatial).collect();
    let catalog = ifc_core::table::property_catalog(m, &elements);
    let mut columns: Vec<Column> = Attribute::ALL.iter().map(|a| Column::Attr(*a)).collect();
    let attrs = columns.len();
    for (pset, props) in &catalog {
        for name in props.keys() {
            if columns.len() - attrs >= MAX_PROPS {
                break;
            }
            columns.push(Column::Prop { pset: pset.clone(), name: name.clone() });
        }
    }
    let cells = ifc_core::table::build_rows(m, &elements, &columns);
    let with_geo: Vec<ElementIndex> = elements.iter().copied().filter(|&e| m.element(e).has_geometry).collect();
    let vols = crate::quantity::mesh_volumes(&scene.geometry, &with_geo);
    let profile_key = crate::filter::Key::Prop(crate::quantity::MATERIAL_PSET.into(), "Profile".into());
    let mut header: Vec<String> = BASE.iter().map(|s| (*s).to_owned()).collect();
    header.extend(columns[attrs..].iter().map(|c| c.header()));
    let mut rows = Vec::with_capacity(elements.len());
    // `build_rows` trả dòng tiêu đề trước.
    for (&e, row) in elements.iter().zip(cells.iter().skip(1)) {
        let el = m.element(e);
        let mut out: Vec<serde_json::Value> = row[..attrs].iter().map(cell_value).collect();
        let parent = el.parent.filter(|&p| !m.element(p).is_spatial).map(|p| m.element(p).global_id.clone());
        out.push(parent.map(serde_json::Value::String).unwrap_or(serde_json::Value::Null));
        let text = |s: Option<String>| s.filter(|s| !s.is_empty()).map(serde_json::Value::String).unwrap_or(serde_json::Value::Null);
        out.push(text(crate::filter::value_of(m, e, &profile_key)));
        out.push(text(Some(crate::quantity::material_grade(m, e))));
        if el.has_geometry {
            let q = crate::quantity::element_quantity(m, &scene.geometry.element_bounds, vols.get(&e).copied(), e);
            out.push(num(q.length.map(|x| x.0), 4));
            out.push(num(q.volume.map(|x| x.0), 6));
            out.push(num(q.weight.map(|x| x.0), 3));
        } else {
            out.extend([serde_json::Value::Null, serde_json::Value::Null, serde_json::Value::Null]);
        }
        let stage = marks.get(&el.global_id).and_then(|mk| mk.stage_on(None)).map(|s| match s {
            Stage::Fab => "fabricated",
            Stage::Del => "delivered",
            Stage::Ere => "erected",
        });
        out.push(stage.map(|s| serde_json::Value::String(s.into())).unwrap_or(serde_json::Value::Null));
        out.extend(row[attrs..].iter().map(cell_value));
        rows.push(out);
    }
    (header, rows)
}

fn csv_field(v: &serde_json::Value) -> String {
    let s = match v {
        serde_json::Value::Null => return String::new(),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

/// CSV UTF-8 (có BOM để Excel đọc đúng chữ có dấu).
pub fn to_csv(header: &[String], rows: &[Vec<serde_json::Value>]) -> String {
    let mut out = String::from("\u{FEFF}");
    out.push_str(&header.iter().map(|h| csv_field(&serde_json::Value::String(h.clone()))).collect::<Vec<_>>().join(","));
    out.push_str("\r\n");
    for r in rows {
        out.push_str(&r.iter().map(csv_field).collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    out
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = e.write_all(bytes);
    e.finish().unwrap_or_default()
}

impl ViewerApp {
    /// Sau khi mở file NAS: nếu server chưa có bảng của file (hoặc bảng cũ), tính rồi gửi lên.
    /// Mỗi khung hình tối đa một file. Chỉ người Sửa trở lên.
    fn tables_tick(&mut self) {
        let Some(project) = self.site_project() else { return };
        if self.server.is_guest() || !self.server.role().is_some_and(|r| r >= Role::Editor) || self.loading.is_some() {
            return;
        }
        let Some((ip, index)) = &self.site.data_index else { return };
        if *ip != project {
            return;
        }
        let Some(scene) = &self.scene else { return };
        let next = self.dir.files.iter().find_map(|f| {
            let key = f.remote.as_ref()?;
            let part = f.part.as_ref()?;
            (!self.site.tables_done.contains(key)).then(|| (key.clone(), part.elements.clone()))
        });
        let Some((key, range)) = next else { return };
        self.site.tables_done.insert(key.clone());
        let (pid, path) = crate::io::split_remote(&key);
        if pid != Some(project) {
            return;
        }
        let Some(entry) = self.server.files.iter().find(|f| f.path == path) else { return };
        let fresh = index.iter().any(|t| t.file == path && t.size == entry.size && t.modified == entry.modified && !t.stale);
        if fresh {
            return;
        }
        let (size, modified, path) = (entry.size, entry.modified, path.to_owned());
        let (header, rows) = build_table(scene, range, &self.site.marks);
        let n = rows.len() as u64;
        let csv = to_csv(&header, &rows);
        let table = api_types::DataTable { file: path.clone(), size, modified, columns: header, rows };
        let json = serde_json::to_vec(&table).unwrap_or_default();
        self.io.put_data(&self.server.settings, key, &path, size, modified, n, gzip(&json), gzip(csv.as_bytes()));
    }

    pub(crate) fn on_data_uploaded(&mut self, key: String, r: Result<(), String>) {
        match r {
            Ok(()) => {
                if let Some(p) = self.site_project() {
                    self.io.data_index(&self.server.settings, p);
                }
            }
            Err(e) => log::warn!("không gửi được bảng thuộc tính của {key}: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_roundtrip() {
        for d in ["1970-01-01", "2000-02-29", "2027-03-01", "2026-12-31"] {
            assert_eq!(date_of(day_number(d).unwrap()), d);
        }
        assert_eq!(day_number("1970-01-02"), Some(1));
        assert_eq!(day_number("2027-03-01").unwrap() - day_number("2027-02-28").unwrap(), 1);
        assert_eq!(show_date("2027-03-05"), "05/03/2027");
    }

    #[test]
    fn offline_marks_replay_on_top_of_server_state() {
        let mut marks: HashMap<String, ErectionMark> = HashMap::new();
        marks.insert("w".into(), ErectionMark { gid: "w".into(), fab: Some("2026-12-01".into()), ..Default::default() });
        // Lắp cột lúc offline; bỏ trạng thái của tường.
        apply_set(&mut marks, &SetErection { gids: vec!["c".into()], stage: Some(Stage::Ere), date: Some("2026-12-28".into()) });
        apply_set(&mut marks, &SetErection { gids: vec!["w".into()], stage: None, date: None });
        assert!(!marks.contains_key("w"));
        assert_eq!(marks["c"].ere.as_deref(), Some("2026-12-28"));
    }

    #[test]
    fn stage_at_dates() {
        let d: Days = [Some(10), Some(12), None];
        assert_eq!(stage_at(&d, Some(9)), None);
        assert_eq!(stage_at(&d, Some(11)), Some(Stage::Fab));
        assert_eq!(stage_at(&d, Some(12)), Some(Stage::Del));
        assert_eq!(stage_at(&d, None), Some(Stage::Del));
    }

    #[test]
    fn csv_quotes_and_bom() {
        let h = vec!["A".to_owned(), "B".to_owned()];
        let rows = vec![vec![serde_json::json!("x, \"y\""), serde_json::json!(1.5)], vec![serde_json::Value::Null, serde_json::json!(true)]];
        assert_eq!(to_csv(&h, &rows), "\u{FEFF}A,B\r\n\"x, \"\"y\"\"\",1.5\r\n,true\r\n");
    }
}
