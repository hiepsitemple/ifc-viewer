//! Tải mô hình không chặn giao diện.
//!
//! - Native: luồng nền, dựng hình song song (rayon).
//! - Web: chạy trên luồng chính nhưng chia nhỏ theo thời gian (~25 ms/lượt) và nhường
//!   trình duyệt giữa các lượt, nên giao diện và thanh tiến độ vẫn cập nhật.

use crate::i18n::tr;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use ifc_core::{IfcModel, ModelGeometry};

pub struct Loaded {
    pub name: String,
    pub model: IfcModel,
    pub geometry: ModelGeometry,
    pub bytes: Arc<Vec<u8>>,
    pub seconds: f64,
}

pub enum LoadMsg {
    Progress { text: String, fraction: f32 },
    Done(Result<Box<Loaded>, String>),
}

pub struct LoadJob {
    pub name: String,
    pub text: String,
    pub fraction: f32,
    rx: Receiver<LoadMsg>,
}

impl LoadJob {
    /// Lấy các thông điệp mới; trả về kết quả khi xong.
    pub fn poll(&mut self) -> Option<Result<Box<Loaded>, String>> {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                LoadMsg::Progress { text, fraction } => {
                    self.text = text;
                    self.fraction = fraction;
                }
                LoadMsg::Done(r) => return Some(r),
            }
        }
        None
    }
}

pub fn spawn(name: String, bytes: Arc<Vec<u8>>, ctx: egui::Context) -> LoadJob {
    let (tx, rx) = channel();
    let job = LoadJob { name: name.clone(), text: tr("Đang đọc file…").into(), fraction: 0.0, rx };
    run(name, bytes, tx, ctx);
    job
}

fn progress_text(done: usize, total: usize) -> (String, f32) {
    (trf!("Dựng hình {done}/{total} phần tử"; done = done, total = total), 0.1 + 0.9 * done as f32 / total.max(1) as f32)
}

#[cfg(not(target_arch = "wasm32"))]
fn run(name: String, bytes: Arc<Vec<u8>>, tx: Sender<LoadMsg>, ctx: egui::Context) {
    std::thread::Builder::new()
        .name("ifc-loader".into())
        .spawn(move || {
            let t0 = std::time::Instant::now();
            let send = |m: LoadMsg| {
                let _ = tx.send(m);
                ctx.request_repaint();
            };
            let tx_progress = std::sync::Mutex::new(tx.clone());
            let ctx2 = ctx.clone();
            let result = ifc_core::load(&bytes, &|stage| {
                let (text, fraction) = match stage {
                    ifc_core::LoadStage::Parsing => (tr("Đang phân tích cấu trúc…").to_owned(), 0.02),
                    ifc_core::LoadStage::Preparing => (tr("Đang chuẩn bị hình học…").to_owned(), 0.08),
                    ifc_core::LoadStage::Meshing(d, t) => progress_text(d, t),
                    ifc_core::LoadStage::Done => (tr("Đang đưa lên GPU…").to_owned(), 1.0),
                };
                if let Ok(tx) = tx_progress.lock() {
                    let _ = tx.send(LoadMsg::Progress { text, fraction });
                }
                ctx2.request_repaint();
            });
            let msg = result
                .map(|l| {
                    Box::new(Loaded {
                        name,
                        model: l.model,
                        geometry: l.geometry,
                        bytes: bytes.clone(),
                        seconds: t0.elapsed().as_secs_f64(),
                    })
                })
                .map_err(|e| e.to_string());
            send(LoadMsg::Done(msg));
        })
        .expect("không tạo được luồng tải");
}

#[cfg(target_arch = "wasm32")]
fn run(name: String, bytes: Arc<Vec<u8>>, tx: Sender<LoadMsg>, ctx: egui::Context) {
    wasm_bindgen_futures::spawn_local(async move {
        let now = || js_sys::Date::now();
        let t0 = now();
        let send = |m: LoadMsg| {
            let _ = tx.send(m);
            ctx.request_repaint();
        };
        send(LoadMsg::Progress { text: tr("Đang phân tích cấu trúc…").into(), fraction: 0.02 });
        yield_now().await;
        let parsed = match ifc_core::parse_model(&bytes) {
            Ok(p) => p,
            Err(e) => return send(LoadMsg::Done(Err(e.to_string()))),
        };
        send(LoadMsg::Progress { text: tr("Đang chuẩn bị hình học…").into(), fraction: 0.08 });
        yield_now().await;
        let shared = ifc_core::GeometryShared::prepare(&bytes, parsed.index.clone());
        let mut gctx = ifc_core::GeometryContext::new(&bytes, &shared);
        let mut acc = ifc_core::Accumulator::new(parsed.model.elements.len(), None);
        let total = parsed.jobs.len();
        let mut done = 0;
        while done < total {
            let slice_start = now();
            while done < total && now() - slice_start < 25.0 {
                let end = (done + 8).min(total);
                gctx.process(&parsed.model, &parsed.jobs[done..end], &mut acc);
                done = end;
            }
            let (text, fraction) = progress_text(done, total);
            send(LoadMsg::Progress { text, fraction });
            yield_now().await;
        }
        drop(gctx);
        let mut geometry = acc.finish();
        geometry.grid_lines = ifc_core::grid::extract(&bytes, parsed.index.clone(), &parsed.model, geometry.origin);
        let loaded = Loaded {
            name,
            model: parsed.model,
            geometry,
            bytes: bytes.clone(),
            seconds: (now() - t0) / 1000.0,
        };
        send(LoadMsg::Done(Ok(Box::new(loaded))));
    });
}

/// Nhường quyền cho trình duyệt (setTimeout 0).
#[cfg(target_arch = "wasm32")]
pub async fn yield_now() {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 0);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}
