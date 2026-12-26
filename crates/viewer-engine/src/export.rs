//! Hộp thoại xuất Excel: chọn phạm vi phần tử và các cột (thuộc tính cơ bản + Pset/Qto).

use crate::i18n::tr;
use std::collections::{BTreeMap, BTreeSet};

use egui::RichText;
use ifc_core::table::{property_catalog, Attribute, Column};
use ifc_core::ElementIndex;
use serde::{Deserialize, Serialize};

use crate::io::Io;
use crate::scene::Scene;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    /// Phần tử có hình đang hiện trong khung 3D.
    Visible,
    /// Mọi phần tử (trừ cấu trúc không gian Project/Site/Building/Storey).
    All,
    /// Phần tử đang chọn, cùng các phần tử con (chọn một tầng = cả tầng).
    Selection,
}

/// Lựa chọn của người dùng, giữ lại giữa các lần mở.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportChoice {
    pub scope: Scope,
    pub attrs: BTreeSet<Attribute>,
    pub props: BTreeSet<(String, String)>,
}

impl Default for ExportChoice {
    fn default() -> Self {
        Self { scope: Scope::Visible, attrs: Attribute::DEFAULT.into_iter().collect(), props: BTreeSet::new() }
    }
}

#[derive(Default)]
pub struct ExportDialog {
    pub open: bool,
    pub choice: ExportChoice,
    filter: String,
    /// Danh mục Pset của phạm vi hiện tại: (phạm vi, số phần tử, danh mục).
    catalog: Option<(Scope, usize, BTreeMap<String, BTreeMap<String, u32>>)>,
}

/// Danh sách phần tử theo phạm vi.
pub fn scope_elements(scene: &Scene, scope: Scope) -> Vec<ElementIndex> {
    let m = &scene.model;
    let n = m.elements.len() as ElementIndex;
    match scope {
        Scope::Visible => (0..n).filter(|&i| m.element(i).has_geometry && scene.is_visible(i)).collect(),
        Scope::All => (0..n).filter(|&i| !m.element(i).is_spatial).collect(),
        Scope::Selection if scene.multi_selection() => {
            scene.selection_elements().into_iter().filter(|&i| !m.element(i).is_spatial).collect()
        }
        Scope::Selection => match scene.selected {
            Some(s) => {
                let d = m.descendants(s);
                let only: Vec<_> = d.iter().copied().filter(|&i| !m.element(i).is_spatial).collect();
                if only.is_empty() { vec![s] } else { only }
            }
            None => vec![],
        },
    }
}

impl ExportDialog {
    pub fn new(choice: ExportChoice) -> Self {
        Self { choice, ..Default::default() }
    }

    pub fn show_dialog(&mut self, ctx: &egui::Context, scene: Option<&Scene>, io: &Io) {
        if !self.open {
            return;
        }
        let Some(scene) = scene else {
            self.open = false;
            return;
        };
        let mut open = true;
        egui::Window::new(tr("📊 Xuất Excel"))
            .open(&mut open)
            .default_width(460.0)
            .default_height(560.0)
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| self.body(ui, scene, io));
        self.open &= open;
        if !self.open {
            self.catalog = None;
        }
    }

    fn body(&mut self, ui: &mut egui::Ui, scene: &Scene, io: &Io) {
        // ---- Phạm vi ----
        ui.label(RichText::new(tr("Xuất những phần tử nào")).strong());
        let count = |s| scope_elements(scene, s).len();
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut self.choice.scope, Scope::Visible, trf!("Đang hiển thị ({})", count(Scope::Visible)));
            ui.radio_value(&mut self.choice.scope, Scope::All, trf!("Tất cả ({})", count(Scope::All)));
            let any = scene.selected.is_some() || scene.multi_selection();
            ui.add_enabled_ui(any, |ui| {
                ui.radio_value(&mut self.choice.scope, Scope::Selection, trf!("Đang chọn ({})", count(Scope::Selection)));
            });
        });
        if self.choice.scope == Scope::Selection && scene.selected.is_none() && !scene.multi_selection() {
            self.choice.scope = Scope::Visible;
        }
        let elements = scope_elements(scene, self.choice.scope);
        let stale = self.catalog.as_ref().is_none_or(|(s, n, _)| *s != self.choice.scope || *n != elements.len());
        if stale {
            self.catalog = Some((self.choice.scope, elements.len(), property_catalog(&scene.model, &elements)));
        }
        ui.separator();

        // ---- Thuộc tính cơ bản ----
        ui.label(RichText::new(tr("Thuộc tính cơ bản")).strong());
        ui.horizontal_wrapped(|ui| {
            for a in Attribute::ALL {
                let mut on = self.choice.attrs.contains(&a);
                if ui.checkbox(&mut on, crate::i18n::tr_dyn(a.label())).changed() {
                    if on {
                        self.choice.attrs.insert(a);
                    } else {
                        self.choice.attrs.remove(&a);
                    }
                }
            }
        });
        ui.separator();

        // ---- Pset / Qto ----
        let catalog = &self.catalog.as_ref().expect("catalog").2;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Property Set / Quantity").strong());
            ui.weak(trf!("({} nhóm)", catalog.len()));
        });
        ui.horizontal(|ui| {
            ui.label("🔍");
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(tr("lọc theo tên Pset hoặc thuộc tính")).desired_width(220.0));
            let f = self.filter.to_lowercase();
            let matches = |ps: &str, p: &str| f.is_empty() || ps.to_lowercase().contains(&f) || p.to_lowercase().contains(&f);
            if ui.small_button(tr("Chọn hết")).on_hover_text(tr("Chọn mọi thuộc tính đang hiện trong danh sách")).clicked() {
                for (ps, props) in catalog {
                    for p in props.keys() {
                        if matches(ps, p) {
                            self.choice.props.insert((ps.clone(), p.clone()));
                        }
                    }
                }
            }
            if ui.small_button(tr("Bỏ hết")).clicked() {
                self.choice.props.clear();
            }
        });

        let f = self.filter.to_lowercase();
        let footer_h = 64.0;
        egui::ScrollArea::vertical()
            .id_salt("export-psets")
            .max_height((ui.available_height() - footer_h).max(120.0))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if catalog.is_empty() {
                    ui.weak(tr("Các phần tử này không có Property Set nào."));
                }
                for (ps, props) in catalog {
                    let pset_hit = f.is_empty() || ps.to_lowercase().contains(&f);
                    let shown: Vec<(&String, &u32)> =
                        props.iter().filter(|(p, _)| pset_hit || p.to_lowercase().contains(&f)).collect();
                    if shown.is_empty() {
                        continue;
                    }
                    let picked = props.keys().filter(|p| self.choice.props.contains(&(ps.clone(), (*p).clone()))).count();
                    let id = ui.make_persistent_id(("export-pset", ps));
                    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, !f.is_empty())
                        .show_header(ui, |ui| {
                            let mut all = picked == props.len();
                            let text = format!("{ps}  ({picked}/{})", props.len());
                            if ui.checkbox(&mut all, text).changed() {
                                for p in props.keys() {
                                    let key = (ps.clone(), p.clone());
                                    if all {
                                        self.choice.props.insert(key);
                                    } else {
                                        self.choice.props.remove(&key);
                                    }
                                }
                            }
                        })
                        .body(|ui| {
                            for (p, n) in shown {
                                let key = (ps.clone(), p.clone());
                                let mut on = self.choice.props.contains(&key);
                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut on, p.as_str()).changed() {
                                        if on {
                                            self.choice.props.insert(key);
                                        } else {
                                            self.choice.props.remove(&key);
                                        }
                                    }
                                    ui.weak(format!("{n}"));
                                });
                            }
                        });
                }
            });

        // ---- Xuất ----
        ui.separator();
        let columns = self.columns();
        ui.horizontal(|ui| {
            ui.label(trf!("{} cột × {} dòng", columns.len(), elements.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = !columns.is_empty() && !elements.is_empty();
                let btn = egui::Button::new(RichText::new(tr("📊 Xuất Excel")).strong());
                if ui.add_enabled(ok, btn).clicked() {
                    let stem = file_stem(&scene.name);
                    match ifc_core::table::to_xlsx_with(&scene.model, &elements, &columns, &stem, column_header) {
                        Ok(bytes) => io.save_file(
                            &format!("{stem}{}.xlsx", scope_suffix(self.choice.scope)),
                            bytes,
                            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                        ),
                        Err(e) => log::error!("xuất Excel lỗi: {e}"),
                    }
                }
                if ui
                    .add_enabled(!elements.is_empty(), egui::Button::new("JSON"))
                    .on_hover_text(tr("Xuất toàn bộ thuộc tính của các phần tử này ra JSON (để tích hợp công cụ khác)"))
                    .clicked()
                {
                    let stem = file_stem(&scene.name);
                    match ifc_core::export::to_json(&scene.model, Some(&elements), true) {
                        Ok(json) => io.save_file(
                            &format!("{stem}{}.json", scope_suffix(self.choice.scope)),
                            json.into_bytes(),
                            "application/json",
                        ),
                        Err(e) => log::error!("xuất JSON lỗi: {e}"),
                    }
                }
            });
        });
    }

    /// Các cột theo thứ tự: thuộc tính cơ bản (thứ tự cố định), rồi Pset theo tên.
    pub fn columns(&self) -> Vec<Column> {
        Attribute::ALL
            .into_iter()
            .filter(|a| self.choice.attrs.contains(a))
            .map(Column::Attr)
            .chain(self.choice.props.iter().map(|(pset, name)| Column::Prop { pset: pset.clone(), name: name.clone() }))
            .collect()
    }
}

/// Tên cột Excel theo ngôn ngữ đang dùng.
fn column_header(c: &Column) -> String {
    match c {
        Column::Attr(a) => crate::i18n::tr_dyn(a.label()),
        Column::Prop { .. } => c.header(),
    }
}

fn file_stem(name: &str) -> String {
    let lower = name.to_lowercase();
    if lower.ends_with(".ifc") { name[..name.len() - 4].to_owned() } else { name.to_owned() }
}

fn scope_suffix(s: Scope) -> &'static str {
    match s {
        Scope::Visible => "-hien-thi",
        Scope::All => "",
        Scope::Selection => "-dang-chon",
    }
}
