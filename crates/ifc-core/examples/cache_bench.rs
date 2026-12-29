//! Đo bản lưu hình đã dựng: `cargo run --release --example cache_bench -- file.ifc`.
fn main() {
    let path = std::env::args().nth(1).expect("đường dẫn file IFC");
    let bytes = std::fs::read(&path).unwrap();
    let t = std::time::Instant::now();
    let l = ifc_core::load(&bytes, &|_| {}).unwrap();
    println!("IFC {:.1} MB: đọc + dựng hình {:.2} s, {} tam giác", bytes.len() as f64 / 1e6, t.elapsed().as_secs_f64(), l.geometry.triangle_count());
    let t = std::time::Instant::now();
    let c = ifc_core::cache::encode(&l.model, &l.geometry);
    println!("bản lưu {:.1} MB, mã hoá {:.2} s", c.len() as f64 / 1e6, t.elapsed().as_secs_f64());
    let t = std::time::Instant::now();
    ifc_core::cache::decode(&c).unwrap();
    println!("giải mã {:.2} s", t.elapsed().as_secs_f64());
}
