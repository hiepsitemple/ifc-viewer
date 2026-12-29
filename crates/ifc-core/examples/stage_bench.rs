//! Thời gian từng bước khi đọc file IFC: `cargo run --release --example stage_bench -- file.ifc`.
use std::sync::Mutex;
use std::time::Instant;

fn main() {
    let path = std::env::args().nth(1).expect("đường dẫn file IFC");
    let bytes = std::fs::read(&path).unwrap();
    let t0 = Instant::now();
    let last: Mutex<(f64, &str)> = Mutex::new((0.0, ""));
    ifc_core::load(&bytes, &|stage| {
        let name = match stage {
            ifc_core::LoadStage::Parsing => "parse",
            ifc_core::LoadStage::Preparing => "prepare",
            ifc_core::LoadStage::Meshing(0, _) => "mesh",
            ifc_core::LoadStage::Meshing(..) => return,
            ifc_core::LoadStage::Done => "done",
        };
        let now = t0.elapsed().as_secs_f64();
        let mut l = last.lock().unwrap();
        if !l.1.is_empty() {
            println!("{:>8}: {:.2} s", l.1, now - l.0);
        }
        *l = (now, name);
    })
    .unwrap();
    println!("   total: {:.2} s", t0.elapsed().as_secs_f64());
}
