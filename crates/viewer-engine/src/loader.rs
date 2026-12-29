//! Tải mô hình không chặn giao diện.
//!
//! - Native: luồng nền, dựng hình song song (rayon).
//! - Web: chạy trên luồng chính nhưng chia nhỏ theo thời gian (~25 ms/lượt) và nhường
//!   trình duyệt giữa các lượt, nên giao diện và thanh tiến độ vẫn cập nhật.

use crate::i18n::tr;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use ifc_core::{IfcModel, ModelGeometry};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;

pub struct Loaded {
    pub name: String,
    pub model: IfcModel,
    pub geometry: ModelGeometry,
    /// Nội dung file IFC (rỗng khi nạp từ hình dựng sẵn trên server).
    pub bytes: Arc<Vec<u8>>,
    /// Dung lượng file IFC gốc.
    pub size: usize,
    /// Nạp từ hình dựng sẵn (không đọc IFC).
    pub from_cache: bool,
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

/// Nạp hình dựng sẵn (`ifc_core::cache`) của một file IFC dung lượng `size`.
pub fn spawn_cached(name: String, cache: Vec<u8>, size: usize, ctx: egui::Context) -> LoadJob {
    let (tx, rx) = channel();
    let job = LoadJob { name: name.clone(), text: tr("Đang mở hình dựng sẵn…").into(), fraction: 0.5, rx };
    let finish = move |cache: Vec<u8>| {
        ifc_core::cache::decode(&cache)
            .map(|l| {
                Box::new(Loaded {
                    name,
                    model: l.model,
                    geometry: l.geometry,
                    bytes: Arc::default(),
                    size,
                    from_cache: true,
                    seconds: 0.0,
                })
            })
            .map_err(|e| e.to_string())
    };
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::Builder::new()
        .name("ifc-cache".into())
        .spawn(move || {
            let t0 = std::time::Instant::now();
            let r = finish(cache).map(|mut l| {
                l.seconds = t0.elapsed().as_secs_f64();
                l
            });
            let _ = tx.send(LoadMsg::Done(r));
            ctx.request_repaint();
        })
        .expect("không tạo được luồng tải");
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(async move {
        // Nhường một lượt để thanh tiến độ kịp hiện trước khi giải nén.
        yield_now().await;
        let t0 = js_sys::Date::now();
        let mut r = finish(cache);
        if let Ok(l) = &mut r {
            l.seconds = (js_sys::Date::now() - t0) / 1000.0;
        }
        let _ = tx.send(LoadMsg::Done(r));
        ctx.request_repaint();
    });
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
                        size: bytes.len(),
                        bytes: bytes.clone(),
                        from_cache: false,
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
        // Worker bắt đầu đọc file ngay, song song với trang chính.
        let mut pool = pool::Pool::start(&bytes);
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
        let model = &parsed.model;
        let mut acc = ifc_core::Accumulator::new(model.elements.len(), None);
        let total = parsed.jobs.len();
        let mut done = 0;
        // Dựng tuần tự tới khi có gốc toạ độ (thường ngay phần tử đầu) để mọi worker dùng chung gốc.
        while done < total && acc.origin().is_none() {
            gctx.process(model, &parsed.jobs[done..done + 1], &mut acc);
            done += 1;
        }
        let ready = match acc.origin() {
            Some(_) if total - done >= 256 => pool.ready().await,
            _ => 0,
        };
        // Chia phần còn lại: trang chính một phần, mỗi worker sẵn sàng một phần.
        let parts = ready + 1;
        let rest = total - done;
        let bounds: Vec<(usize, usize)> = (0..parts).map(|i| (done + rest * i / parts, done + rest * (i + 1) / parts)).collect();
        let pending = pool.mesh(&bounds[1..], acc.origin().unwrap_or_default(), model, &parsed.jobs);
        let mut counted = done;
        mesh_slices(&mut gctx, model, &parsed.jobs, bounds[0], &mut acc, &mut counted, total, &send).await;
        for (range, result) in pending {
            let part = match result.await {
                Ok(v) => v.dyn_into::<js_sys::Uint8Array>().ok().and_then(|a| ifc_core::cache::decode_part(&a.to_vec(), model.elements.len()).ok()),
                Err(_) => None,
            };
            match part {
                Some(g) => {
                    acc.merge_geometry(g);
                    counted += range.1 - range.0;
                    let (text, fraction) = progress_text(counted, total);
                    send(LoadMsg::Progress { text, fraction });
                    yield_now().await;
                }
                // Worker lỗi: trang chính tự dựng phần đó.
                None => mesh_slices(&mut gctx, model, &parsed.jobs, range, &mut acc, &mut counted, total, &send).await,
            }
        }
        drop(pool);
        drop(gctx);
        let mut geometry = acc.finish();
        geometry.grid_lines = ifc_core::grid::extract(&bytes, parsed.index.clone(), &parsed.model, geometry.origin);
        let loaded = Loaded {
            name,
            model: parsed.model,
            geometry,
            size: bytes.len(),
            bytes: bytes.clone(),
            from_cache: false,
            seconds: (now() - t0) / 1000.0,
        };
        send(LoadMsg::Done(Ok(Box::new(loaded))));
    });
}

/// Dựng `jobs[range]` trên luồng chính, chia lượt ~25 ms và nhường trình duyệt giữa các lượt.
#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
async fn mesh_slices(
    gctx: &mut ifc_core::GeometryContext<'_>,
    model: &IfcModel,
    jobs: &[ifc_core::GeometryJob],
    range: (usize, usize),
    acc: &mut ifc_core::Accumulator,
    counted: &mut usize,
    total: usize,
    send: &impl Fn(LoadMsg),
) {
    let mut at = range.0;
    while at < range.1 {
        let slice_start = js_sys::Date::now();
        while at < range.1 && js_sys::Date::now() - slice_start < 25.0 {
            let end = (at + 8).min(range.1);
            gctx.process(model, &jobs[at..end], acc);
            *counted += end - at;
            at = end;
        }
        let (text, fraction) = progress_text(*counted, total);
        send(LoadMsg::Progress { text, fraction });
        yield_now().await;
    }
}

/// Web Worker dựng hình (crate `mesh-worker`, trunk build ra `ifc-mesh-worker_loader.js`).
#[cfg(target_arch = "wasm32")]
mod pool {
    use wasm_bindgen::prelude::*;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    const SCRIPT: &str = "./ifc-mesh-worker_loader.js";
    /// File nhỏ hơn thì dựng thẳng trên trang chính (khởi động worker không đáng).
    const MIN_BYTES: usize = 2 * 1024 * 1024;
    const MAX_WORKERS: usize = 4;
    /// Chờ worker khởi động tối đa (ms); quá thì trang chính tự dựng.
    const READY_TIMEOUT_MS: i32 = 15_000;

    pub struct Pool {
        workers: Vec<(web_sys::Worker, JsFuture)>,
        ready: Vec<web_sys::Worker>,
    }

    /// Promise hoàn thành ở tin nhắn kế tiếp của worker (bị từ chối nếu worker lỗi).
    fn next_message(w: &web_sys::Worker, on_ready: Option<js_sys::Uint8Array>) -> js_sys::Promise {
        js_sys::Promise::new(&mut |resolve: js_sys::Function, reject: js_sys::Function| {
            let w2 = w.clone();
            let bytes = on_ready.clone();
            let on_msg = Closure::once_into_js(move |e: web_sys::MessageEvent| {
                // Worker báo sẵn sàng: gửi file ngay để nó bắt đầu đọc.
                if let Some(b) = &bytes {
                    let _ = w2.post_message(b);
                }
                let _ = resolve.call1(&JsValue::NULL, &e.data());
            });
            let on_err = Closure::once_into_js(move |e: JsValue| {
                let _ = reject.call1(&JsValue::NULL, &e);
            });
            w.set_onmessage(Some(on_msg.unchecked_ref()));
            w.set_onerror(Some(on_err.unchecked_ref()));
        })
    }

    fn timeout(ms: i32) -> js_sys::Promise {
        js_sys::Promise::new(&mut |_resolve: js_sys::Function, reject: js_sys::Function| {
            if let Some(win) = web_sys::window() {
                let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(&reject, ms);
            }
        })
    }

    impl Pool {
        pub fn start(bytes: &[u8]) -> Self {
            let mut workers = Vec::new();
            let Some(win) = web_sys::window() else { return Self { workers, ready: Vec::new() } };
            let n = (win.navigator().hardware_concurrency() as usize).saturating_sub(1).min(MAX_WORKERS);
            if bytes.len() >= MIN_BYTES {
                for _ in 0..n {
                    let Ok(w) = web_sys::Worker::new(SCRIPT) else { break };
                    let ready = next_message(&w, Some(js_sys::Uint8Array::from(bytes)));
                    let ready = js_sys::Promise::race(&js_sys::Array::of2(&ready, &timeout(READY_TIMEOUT_MS)));
                    workers.push((w, JsFuture::from(ready)));
                }
            }
            Self { workers, ready: Vec::new() }
        }

        /// Chờ các worker khởi động xong; trả về số worker dùng được.
        pub async fn ready(&mut self) -> usize {
            for (w, ready) in std::mem::take(&mut self.workers) {
                match ready.await {
                    Ok(v) if v.as_string().as_deref() == Some("ready") => self.ready.push(w),
                    _ => w.terminate(),
                }
            }
            self.ready.len()
        }

        /// Giao mỗi worker sẵn sàng một khoảng `jobs[đầu..cuối]` (kèm express id, chỉ số và loại
        /// IFC của phần tử: worker không tự phân tích file); trả về kết quả chờ theo từng khoảng.
        pub fn mesh(
            &self,
            parts: &[(usize, usize)],
            origin: [f64; 3],
            model: &ifc_core::IfcModel,
            jobs: &[ifc_core::GeometryJob],
        ) -> Vec<((usize, usize), JsFuture)> {
            self.ready
                .iter()
                .zip(parts)
                .map(|(w, &(a, b))| {
                    let part = &jobs[a..b];
                    let ids: Vec<u32> = part.iter().map(|j| j.express_id).collect();
                    let elems: Vec<u32> = part.iter().map(|j| j.element).collect();
                    let types = part.iter().map(|j| model.element(j.element).ifc_type.as_str()).collect::<Vec<_>>().join("\n");
                    let result = next_message(w, None);
                    let msg = js_sys::Array::new();
                    for x in [origin[0], origin[1], origin[2], model.elements.len() as f64] {
                        msg.push(&JsValue::from_f64(x));
                    }
                    msg.push(&js_sys::Uint32Array::from(&ids[..]));
                    msg.push(&js_sys::Uint32Array::from(&elems[..]));
                    msg.push(&JsValue::from_str(&types));
                    let _ = w.post_message(&msg);
                    ((a, b), JsFuture::from(result))
                })
                .collect()
        }
    }

    impl Drop for Pool {
        fn drop(&mut self) {
            for w in self.ready.iter().chain(self.workers.iter().map(|(w, _)| w)) {
                w.terminate();
            }
        }
    }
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
