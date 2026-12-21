//! `ifc-cli`: thông tin, cây không gian, xuất JSON và benchmark cho file IFC.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::Context;
use clap::{Parser, Subcommand};
use ifc_core::{ElementIndex, IfcModel};

#[derive(Parser)]
#[command(name = "ifc-cli", version, about = "Công cụ dòng lệnh cho ifc-core")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Thống kê: schema, số phần tử, tam giác, thời gian parse/dựng hình.
    Info { file: PathBuf },
    /// In cây không gian Project → Site → Building → Storey → Element.
    Tree {
        file: PathBuf,
        /// Độ sâu tối đa.
        #[arg(long, default_value_t = 6)]
        depth: usize,
    },
    /// Xuất phần tử + Property Set ra JSON.
    Json {
        file: PathBuf,
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Chỉ xuất phần tử thuộc lớp này (ví dụ IfcWall).
        #[arg(long)]
        ifc_type: Option<String>,
    },
    /// Kiểm tra hồi quy: lỗi nếu có phần tử dựng hình thất bại hoặc không có tam giác.
    Check { files: Vec<PathBuf> },
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Info { file } => info(&file),
        Cmd::Tree { file, depth } => {
            let bytes = read(&file)?;
            let parsed = ifc_core::parse_model(&bytes)?;
            for &r in &parsed.model.roots {
                print_tree(&parsed.model, r, 0, depth);
            }
            Ok(())
        }
        Cmd::Json { file, out, ifc_type } => {
            let bytes = read(&file)?;
            let model = ifc_core::parse_model(&bytes)?.model;
            let only: Option<Vec<ElementIndex>> = ifc_type.map(|t| {
                (0..model.elements.len() as u32)
                    .filter(|&i| model.element(i).ifc_type.eq_ignore_ascii_case(&t))
                    .collect()
            });
            let json = ifc_core::export::to_json(&model, only.as_deref(), true)?;
            match out {
                Some(p) => std::fs::write(&p, json).with_context(|| format!("ghi {}", p.display()))?,
                None => println!("{json}"),
            }
            Ok(())
        }
        Cmd::Check { files } => {
            let mut bad = 0;
            for f in &files {
                let bytes = read(f)?;
                let loaded = ifc_core::load(&bytes, &|_| {})?;
                let jobs = loaded.model.elements.iter().filter(|e| e.has_geometry).count();
                let ok = loaded.geometry.failures.is_empty() && loaded.geometry.triangle_count() > 0;
                println!(
                    "{} {}: {} phần tử có hình, {} lỗi, {} tam giác",
                    if ok { "OK  " } else { "FAIL" },
                    f.display(),
                    jobs,
                    loaded.geometry.failures.len(),
                    loaded.geometry.triangle_count()
                );
                bad += usize::from(!ok);
            }
            anyhow::ensure!(bad == 0, "{bad} file không đạt");
            Ok(())
        }
    }
}

fn read(path: &PathBuf) -> anyhow::Result<Vec<u8>> {
    std::fs::read(path).with_context(|| format!("đọc {}", path.display()))
}

fn info(file: &PathBuf) -> anyhow::Result<()> {
    let bytes = read(file)?;
    let t0 = Instant::now();
    let parsed = ifc_core::parse_model(&bytes)?;
    let t_parse = t0.elapsed();
    let shared = ifc_core::GeometryShared::prepare(&bytes, parsed.index.clone());
    let t1 = Instant::now();
    let geom = ifc_core::build_geometry(&bytes, &parsed.model, &parsed.jobs, &shared, &|_, _| {});
    let t_geom = t1.elapsed();
    let m = &parsed.model;

    println!("File:        {} ({:.1} MB)", file.display(), bytes.len() as f64 / 1e6);
    println!("Schema:      {}", m.schema);
    println!("Dự án:       {}", m.project_name().unwrap_or("-"));
    println!("Phần tử:     {} ({} cần dựng hình)", m.elements.len(), parsed.jobs.len());
    println!("Tầng:        {}", m.storeys.iter().map(|&s| m.element(s).label()).collect::<Vec<_>>().join(", "));
    println!("Pset/Qto:    {}", m.property_sets.len());
    println!("Đỉnh:        {}", geom.vertices.len());
    println!("Tam giác:    {} ({} trong suốt)", geom.triangle_count(), geom.transparent_indices.len() / 3);
    println!("Gốc toạ độ:  {:?}", geom.origin);
    println!("Kích thước:  {:?} m", geom.bounds.size());
    println!("Thời gian:   parse {:.0} ms, dựng hình {:.0} ms", t_parse.as_secs_f64() * 1e3, t_geom.as_secs_f64() * 1e3);
    println!("Theo loại:");
    for (t, n) in &m.type_counts {
        println!("  {t:<28} {n}");
    }
    if !geom.failures.is_empty() {
        println!("Lỗi dựng hình ({}):", geom.failures.len());
        for (i, msg) in geom.failures.iter().take(20) {
            let e = m.element(*i);
            println!("  #{} {}: {msg}", e.express_id, e.ifc_type);
        }
    }
    Ok(())
}

fn print_tree(m: &IfcModel, i: ElementIndex, level: usize, max: usize) {
    if level > max {
        return;
    }
    let e = m.element(i);
    let extra = e.elevation.map(|z| format!(" (cao độ {z})")).unwrap_or_default();
    println!("{}{} [{}]{}", "  ".repeat(level), e.label(), e.ifc_type, extra);
    for &c in &e.children {
        print_tree(m, c, level + 1, max);
    }
}
