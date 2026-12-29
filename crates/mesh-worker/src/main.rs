//! Web Worker dựng hình cho bản web.
//!
//! Trình duyệt chỉ cho WASM một luồng, nên trang chính chia việc dựng hình cho vài worker.
//! Worker báo `"ready"` khi đã sẵn sàng nhận tin, rồi nhận hai tin nhắn:
//! 1. `Uint8Array`: nội dung file IFC. Worker chỉ lập chỉ mục bản ghi và chuẩn bị hình học (lỗ
//!    mở, màu), không phân tích thuộc tính: việc đó trang chính làm cùng lúc.
//! 2. `[x, y, z, số phần tử, Uint32Array express id, Uint32Array chỉ số phần tử, "loại\nloại…"]`:
//!    dựng các phần tử này với gốc toạ độ chung (danh sách do trang chính phân tích, nên chỉ số
//!    phần tử khớp nhau), rồi trả về `Uint8Array` ([`ifc_core::cache::encode_part`]) hoặc chuỗi
//!    báo lỗi.
//!
//! Bản desktop dựng hình nhiều luồng bằng rayon nên không dùng crate này (`main` rỗng).

#[cfg(target_arch = "wasm32")]
mod worker {
    use std::cell::RefCell;

    use ifc_core::{Accumulator, Element, GeometryContext, GeometryJob, GeometryShared, IfcModel};
    use wasm_bindgen::prelude::*;
    use wasm_bindgen::JsCast;

    struct State {
        bytes: Vec<u8>,
        shared: GeometryShared,
    }

    thread_local! {
        static STATE: RefCell<Option<Result<State, String>>> = const { RefCell::new(None) };
    }

    fn load(bytes: Vec<u8>) -> Result<State, String> {
        if bytes.is_empty() {
            return Err("file rỗng".into());
        }
        let shared = GeometryShared::from_content(&bytes);
        Ok(State { bytes, shared })
    }

    /// Mô hình tối thiểu: khi dựng hình chỉ cần loại IFC của phần tử (màu mặc định).
    fn blank(ifc_type: String) -> Element {
        Element {
            express_id: 0,
            global_id: String::new(),
            ifc_type,
            name: None,
            description: None,
            object_type: None,
            tag: None,
            elevation: None,
            parent: None,
            children: Vec::new(),
            storey: None,
            property_sets: Vec::new(),
            type_object: None,
            is_spatial: false,
            has_geometry: true,
        }
    }

    fn mesh(msg: &js_sys::Array) -> Result<Vec<u8>, String> {
        let bad = || "tin nhắn sai".to_owned();
        let num = |i: u32| msg.get(i).as_f64().ok_or_else(bad);
        let origin = [num(0)?, num(1)?, num(2)?];
        let count = num(3)? as usize;
        let ids = msg.get(4).dyn_into::<js_sys::Uint32Array>().map_err(|_| bad())?.to_vec();
        let elems = msg.get(5).dyn_into::<js_sys::Uint32Array>().map_err(|_| bad())?.to_vec();
        let types = msg.get(6).as_string().ok_or_else(bad)?;
        if ids.len() != elems.len() || elems.iter().any(|&e| e as usize >= count) {
            return Err(bad());
        }
        let mut model = IfcModel { elements: (0..count).map(|_| blank(String::new())).collect(), ..Default::default() };
        for (&e, t) in elems.iter().zip(types.split('\n')) {
            model.elements[e as usize].ifc_type = t.to_owned();
        }
        let jobs: Vec<GeometryJob> = ids.iter().zip(&elems).map(|(&express_id, &element)| GeometryJob { element, express_id }).collect();
        STATE.with(|s| {
            let s = s.borrow();
            let st = s.as_ref().ok_or("chưa nhận file")?.as_ref().map_err(|e| e.clone())?;
            let mut ctx = GeometryContext::new(&st.bytes, &st.shared);
            let mut acc = Accumulator::new(count, Some(origin));
            ctx.process(&model, &jobs, &mut acc);
            Ok(ifc_core::cache::encode_part(&acc.finish()))
        })
    }

    pub fn run() {
        let scope: web_sys::DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
        let reply = scope.clone();
        let on_message = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |e: web_sys::MessageEvent| {
            let data = e.data();
            if let Some(arr) = data.dyn_ref::<js_sys::Uint8Array>() {
                let st = load(arr.to_vec());
                STATE.with(|s| *s.borrow_mut() = Some(st));
            } else if let Some(job) = data.dyn_ref::<js_sys::Array>() {
                let _ = match mesh(job) {
                    Ok(out) => {
                        let arr = js_sys::Uint8Array::from(&out[..]);
                        reply.post_message_with_transfer(&arr, &js_sys::Array::of1(&arr.buffer()))
                    }
                    Err(msg) => reply.post_message(&JsValue::from_str(&msg)),
                };
            }
        });
        scope.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        on_message.forget();
        // Báo trang chính: từ giờ tin nhắn không bị mất (wasm khởi động xong mới gắn onmessage).
        let _ = scope.post_message(&JsValue::from_str("ready"));
    }
}

fn main() {
    #[cfg(target_arch = "wasm32")]
    worker::run();
}
