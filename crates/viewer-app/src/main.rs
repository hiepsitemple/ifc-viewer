//! Entry point: desktop (`cargo run -p viewer-app [file.ifc]`) và web (`trunk build`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // ẩn console trên Windows (bản release)

use viewer_engine::{ViewerApp, APP_TITLE};

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,viewer_engine=info")).init();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_TITLE)
            .with_inner_size([1400.0, 900.0])
            .with_min_inner_size([640.0, 400.0])
            .with_drag_and_drop(true),
        renderer: eframe::Renderer::Wgpu,
        // Thư mục lưu cài đặt khác (chạy thử không đụng cài đặt thật): `IFC_VIEWER_CONFIG`.
        persistence_path: std::env::var_os("IFC_VIEWER_CONFIG").filter(|p| !p.is_empty()).map(|p| std::path::PathBuf::from(p).join("app.ron")),
        ..Default::default()
    };
    eframe::run_native(APP_TITLE, options, Box::new(|cc| Ok(Box::new(ViewerApp::new(cc)))))
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast;

    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window().and_then(|w| w.document()).expect("no document");
        document.set_title(APP_TITLE);
        let canvas = document
            .get_element_by_id("ifc_canvas")
            .expect("thiếu <canvas id=\"ifc_canvas\">")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("ifc_canvas không phải canvas");
        let result = eframe::WebRunner::new()
            .start(canvas, eframe::WebOptions::default(), Box::new(|cc| Ok(Box::new(ViewerApp::new(cc)))))
            .await;
        // Ẩn màn hình chờ, báo lỗi nếu không khởi động được (ví dụ trình duyệt không có WebGL2).
        if let Some(loading) = document.get_element_by_id("loading") {
            match result {
                Ok(()) => loading.remove(),
                Err(e) => loading.set_inner_html(&format!("<p>Không khởi động được viewer.</p><pre>{e:?}</pre>")),
            }
        }
    });
}
