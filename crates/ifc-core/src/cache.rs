//! Lưu / đọc mô hình đã dựng hình ([`LoadedModel`]) dạng nhị phân gọn.
//!
//! Dùng để lưu sẵn trên server: người đầu tiên mở file IFC dựng hình rồi gửi kết quả lên,
//! những người sau tải bản này về là hiện ngay, không phải đọc IFC và dựng hình lại.
//!
//! Định dạng: `IFCG` · phiên bản `u32` · luồng zlib gồm mô hình và hình học (little-endian).
//! Hình học được nén gọn: toạ độ làm tròn [`QUANT`] (0,1 mm) ghi dạng hiệu số, pháp tuyến 1 byte
//! mỗi trục, (phần tử, màu) theo từng dải đỉnh, index ghi dạng hiệu số. File Tekla 36 MB
//! (2,8 triệu tam giác) còn khoảng 4 MB, nhỏ hơn cả file IFC nén.
//! Đổi cách đọc IFC hay dựng hình (kết quả khác đi) thì tăng [`VERSION`]: bản cũ tự bị bỏ.

use std::io::{Read, Write};

use rustc_hash::FxHashMap;

use crate::geometry::{Aabb, MeshRange, ModelGeometry, Vertex};
use crate::grid::GridLine;
use crate::model::*;
use crate::LoadedModel;

/// Phiên bản định dạng + cách dựng hình. Tăng khi kết quả đọc / dựng hình thay đổi.
pub const VERSION: u32 = 1;
const MAGIC: &[u8; 4] = b"IFCG";
/// Số bước làm tròn toạ độ trên một mét (1e4: 0,1 mm).
pub const QUANT: f64 = 1e4;
/// Giới hạn dung lượng sau giải nén (chặn dữ liệu độc làm tràn bộ nhớ).
const MAX_RAW: u64 = 1 << 30;

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("không phải dữ liệu hình đã dựng")]
    NotCache,
    #[error("dữ liệu hình đã dựng thuộc phiên bản khác ({0})")]
    Version(u32),
    #[error("dữ liệu hình đã dựng bị hỏng")]
    Corrupt,
}

// ---------------------------------------------------------------------------
// Ghi
// ---------------------------------------------------------------------------

struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i64(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn len(&mut self, n: usize) {
        self.u32(n as u32);
    }
    fn var(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    fn svar(&mut self, v: i64) {
        self.var(((v << 1) ^ (v >> 63)) as u64);
    }
    /// Danh sách index: hiệu số với index trước.
    fn indices(&mut self, v: &[u32]) {
        self.len(v.len());
        let mut prev = 0i64;
        for &i in v {
            self.svar(i as i64 - prev);
            prev = i as i64;
        }
    }
    fn str(&mut self, s: &str) {
        self.len(s.len());
        self.0.extend_from_slice(s.as_bytes());
    }
    fn opt_str(&mut self, s: &Option<String>) {
        match s {
            Some(s) => {
                self.u8(1);
                self.str(s);
            }
            None => self.u8(0),
        }
    }
    fn opt_u32(&mut self, v: Option<u32>) {
        match v {
            Some(v) => {
                self.u8(1);
                self.u32(v);
            }
            None => self.u8(0),
        }
    }
    fn u32s(&mut self, v: &[u32]) {
        self.len(v.len());
        self.0.extend_from_slice(bytemuck::cast_slice(v));
    }
    fn f32x3(&mut self, v: [f32; 3]) {
        for x in v {
            self.f32(x);
        }
    }
    fn aabb(&mut self, b: &Aabb) {
        self.f32x3(b.min);
        self.f32x3(b.max);
    }
    fn value(&mut self, v: &PropertyValue) {
        match v {
            PropertyValue::Text(s) => {
                self.u8(0);
                self.str(s);
            }
            PropertyValue::Real(x) => {
                self.u8(1);
                self.f64(*x);
            }
            PropertyValue::Integer(i) => {
                self.u8(2);
                self.i64(*i);
            }
            PropertyValue::Bool(b) => {
                self.u8(3);
                self.u8(*b as u8);
            }
            PropertyValue::List(l) => {
                self.u8(4);
                self.len(l.len());
                for x in l {
                    self.value(x);
                }
            }
            PropertyValue::Null => self.u8(5),
        }
    }
}

/// Làm tròn một toạ độ (mét) về bước [`QUANT`].
fn quant(x: f32) -> i64 {
    let q = (x as f64 * QUANT).round();
    if q.is_finite() { q as i64 } else { 0 }
}

/// Mã hoá và nén mô hình đã dựng hình.
pub fn encode(m: &IfcModel, g: &ModelGeometry) -> Vec<u8> {
    let mut z = compressor();
    z.write_all(&encode_body(m, g)).expect("ghi vào bộ nhớ");
    z.finish().expect("ghi vào bộ nhớ")
}

/// Bộ nén đã ghi sẵn phần đầu (`IFCG` + phiên bản): ghi [`encode_body`] vào (một lần hoặc từng
/// đoạn, để trình duyệt không bị đứng) rồi `finish()`.
pub fn compressor() -> flate2::write::ZlibEncoder<Vec<u8>> {
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    flate2::write::ZlibEncoder::new(out, flate2::Compression::new(6))
}

/// Phần thân chưa nén (nhanh: dùng được ngay trên luồng giao diện).
pub fn encode_body(m: &IfcModel, g: &ModelGeometry) -> Vec<u8> {
    let mut w = W(Vec::with_capacity(64 + g.vertices.len() * 8));
    // ---- Mô hình ----
    w.str(&m.schema);
    w.len(m.elements.len());
    for e in &m.elements {
        w.u32(e.express_id);
        w.str(&e.global_id);
        w.str(&e.ifc_type);
        w.opt_str(&e.name);
        w.opt_str(&e.description);
        w.opt_str(&e.object_type);
        w.opt_str(&e.tag);
        match e.elevation {
            Some(v) => {
                w.u8(1);
                w.f64(v);
            }
            None => w.u8(0),
        }
        w.opt_u32(e.parent);
        w.u32s(&e.children);
        w.opt_u32(e.storey);
        w.u32s(&e.property_sets);
        match &e.type_object {
            Some(t) => {
                w.u8(1);
                w.u32(t.express_id);
                w.str(&t.ifc_type);
                w.opt_str(&t.name);
            }
            None => w.u8(0),
        }
        w.u8(e.is_spatial as u8);
        w.u8(e.has_geometry as u8);
    }
    w.len(m.property_sets.len());
    for p in &m.property_sets {
        w.u32(p.express_id);
        w.str(&p.name);
        w.u8(matches!(p.kind, PropertySetKind::Quantities) as u8);
        w.u8(p.from_type as u8);
        w.len(p.properties.len());
        for pr in &p.properties {
            w.str(&pr.name);
            w.value(&pr.value);
            w.opt_str(&pr.unit);
        }
    }
    w.u32s(&m.roots);
    w.u32s(&m.storeys);
    w.len(m.type_counts.len());
    for (t, n) in &m.type_counts {
        w.str(t);
        w.u32(*n);
    }
    // ---- Hình học ----
    for x in g.origin {
        w.f64(x);
    }
    w.len(g.vertices.len());
    let mut prev = [0i64; 3];
    for v in &g.vertices {
        for k in 0..3 {
            let q = quant(v.position[k]);
            w.svar(q - prev[k]);
            prev[k] = q;
        }
    }
    for v in &g.vertices {
        for k in 0..3 {
            w.u8((v.normal[k].clamp(-1.0, 1.0) * 127.0).round() as i8 as u8);
        }
    }
    // (phần tử, màu) theo dải đỉnh liền nhau.
    let mut runs: Vec<(u32, u32, [u8; 4])> = Vec::new();
    for v in &g.vertices {
        match runs.last_mut() {
            Some((n, e, c)) if *e == v.element && *c == v.color => *n += 1,
            _ => runs.push((1, v.element, v.color)),
        }
    }
    w.len(runs.len());
    for (n, e, c) in runs {
        w.var(n as u64);
        w.var(e as u64);
        w.0.extend_from_slice(&c);
    }
    w.indices(&g.opaque_indices);
    w.indices(&g.transparent_indices);
    w.len(g.element_bounds.len());
    w.aabb(&g.bounds);
    w.len(g.ranges.len());
    for r in &g.ranges {
        w.var(r.element as u64);
        w.u8(r.transparent as u8);
        w.var(r.start as u64);
        w.var(r.count as u64);
    }
    w.len(g.failures.len());
    for (e, msg) in &g.failures {
        w.u32(*e);
        w.str(msg);
    }
    w.len(g.grid_lines.len());
    for l in &g.grid_lines {
        w.u32(l.element);
        w.str(&l.tag);
        w.f32x3(l.start);
        w.f32x3(l.end);
    }
    w.0
}

// ---------------------------------------------------------------------------
// Đọc
// ---------------------------------------------------------------------------

struct R<'a> {
    b: &'a [u8],
    at: usize,
}

type Res<T> = Result<T, CacheError>;

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len()).ok_or(CacheError::Corrupt)?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn arr<const N: usize>(&mut self) -> Res<[u8; N]> {
        Ok(self.take(N)?.try_into().unwrap())
    }
    fn u8(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }
    fn bool(&mut self) -> Res<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(CacheError::Corrupt),
        }
    }
    fn u32(&mut self) -> Res<u32> {
        Ok(u32::from_le_bytes(self.arr()?))
    }
    fn i64(&mut self) -> Res<i64> {
        Ok(i64::from_le_bytes(self.arr()?))
    }
    fn f32(&mut self) -> Res<f32> {
        Ok(f32::from_le_bytes(self.arr()?))
    }
    fn f64(&mut self) -> Res<f64> {
        Ok(f64::from_le_bytes(self.arr()?))
    }
    /// Số phần tử của một danh sách, mỗi phần tử ít nhất `min` byte (chặn số khổng lồ từ dữ liệu hỏng).
    fn len(&mut self, min: usize) -> Res<usize> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min.max(1)) > self.b.len() - self.at {
            return Err(CacheError::Corrupt);
        }
        Ok(n)
    }
    fn var(&mut self) -> Res<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.u8()?;
            v |= ((b & 0x7f) as u64) << shift;
            if b < 0x80 {
                return Ok(v);
            }
        }
        Err(CacheError::Corrupt)
    }
    fn svar(&mut self) -> Res<i64> {
        let v = self.var()?;
        Ok((v >> 1) as i64 ^ -((v & 1) as i64))
    }
    fn var32(&mut self) -> Res<u32> {
        u32::try_from(self.var()?).map_err(|_| CacheError::Corrupt)
    }
    fn indices(&mut self) -> Res<Vec<u32>> {
        let n = self.len(1)?;
        let mut out = Vec::with_capacity(n);
        let mut prev = 0i64;
        for _ in 0..n {
            prev += self.svar()?;
            out.push(u32::try_from(prev).map_err(|_| CacheError::Corrupt)?);
        }
        Ok(out)
    }
    fn str(&mut self) -> Res<String> {
        let n = self.len(1)?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| CacheError::Corrupt)
    }
    fn opt_str(&mut self) -> Res<Option<String>> {
        Ok(if self.bool()? { Some(self.str()?) } else { None })
    }
    fn opt_u32(&mut self) -> Res<Option<u32>> {
        Ok(if self.bool()? { Some(self.u32()?) } else { None })
    }
    fn u32s(&mut self) -> Res<Vec<u32>> {
        let n = self.len(4)?;
        Ok(self.take(n * 4)?.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect())
    }
    fn f32x3(&mut self) -> Res<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    fn aabb(&mut self) -> Res<Aabb> {
        Ok(Aabb { min: self.f32x3()?, max: self.f32x3()? })
    }
    fn value(&mut self, depth: u32) -> Res<PropertyValue> {
        if depth > 32 {
            return Err(CacheError::Corrupt);
        }
        Ok(match self.u8()? {
            0 => PropertyValue::Text(self.str()?),
            1 => PropertyValue::Real(self.f64()?),
            2 => PropertyValue::Integer(self.i64()?),
            3 => PropertyValue::Bool(self.bool()?),
            4 => {
                let n = self.len(1)?;
                PropertyValue::List((0..n).map(|_| self.value(depth + 1)).collect::<Res<_>>()?)
            }
            5 => PropertyValue::Null,
            _ => return Err(CacheError::Corrupt),
        })
    }
}

/// Giải mã dữ liệu do [`encode`] tạo. Kiểm tra chỉ số phần tử / đỉnh để dữ liệu hỏng không làm
/// app lỗi về sau.
pub fn decode(bytes: &[u8]) -> Result<LoadedModel, CacheError> {
    if bytes.len() < 8 || &bytes[..4] != MAGIC {
        return Err(CacheError::NotCache);
    }
    let v = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if v != VERSION {
        return Err(CacheError::Version(v));
    }
    let mut raw = Vec::with_capacity(bytes.len() * 6);
    flate2::read::ZlibDecoder::new(&bytes[8..]).take(MAX_RAW).read_to_end(&mut raw).map_err(|_| CacheError::Corrupt)?;
    let mut r = R { b: &raw, at: 0 };
    let mut m = IfcModel { schema: r.str()?, ..Default::default() };
    let n = r.len(16)?;
    m.elements.reserve(n);
    for _ in 0..n {
        let express_id = r.u32()?;
        let global_id = r.str()?;
        let ifc_type = r.str()?;
        let name = r.opt_str()?;
        let description = r.opt_str()?;
        let object_type = r.opt_str()?;
        let tag = r.opt_str()?;
        let elevation = if r.bool()? { Some(r.f64()?) } else { None };
        let parent = r.opt_u32()?;
        let children = r.u32s()?;
        let storey = r.opt_u32()?;
        let property_sets = r.u32s()?;
        let type_object = if r.bool()? { Some(TypeObject { express_id: r.u32()?, ifc_type: r.str()?, name: r.opt_str()? }) } else { None };
        let is_spatial = r.bool()?;
        let has_geometry = r.bool()?;
        m.elements.push(Element {
            express_id,
            global_id,
            ifc_type,
            name,
            description,
            object_type,
            tag,
            elevation,
            parent,
            children,
            storey,
            property_sets,
            type_object,
            is_spatial,
            has_geometry,
        });
    }
    let n = r.len(8)?;
    m.property_sets.reserve(n);
    for _ in 0..n {
        let express_id = r.u32()?;
        let name = r.str()?;
        let kind = if r.bool()? { PropertySetKind::Quantities } else { PropertySetKind::Properties };
        let from_type = r.bool()?;
        let k = r.len(6)?;
        let properties = (0..k).map(|_| Ok(Property { name: r.str()?, value: r.value(0)?, unit: r.opt_str()? })).collect::<Res<_>>()?;
        m.property_sets.push(PropertySet { express_id, name, kind, from_type, properties });
    }
    m.roots = r.u32s()?;
    m.storeys = r.u32s()?;
    let n = r.len(8)?;
    m.type_counts = (0..n).map(|_| Ok((r.str()?, r.u32()?))).collect::<Res<_>>()?;
    let mut ids = FxHashMap::default();
    for (i, e) in m.elements.iter().enumerate() {
        ids.entry(e.express_id).or_insert(i as ElementIndex);
    }
    m.id_to_index = ids;

    let mut g = ModelGeometry { origin: [r.f64()?, r.f64()?, r.f64()?], ..Default::default() };
    let n = r.len(6)?;
    g.vertices = vec![Vertex { position: [0.0; 3], normal: [0.0; 3], color: [0; 4], element: 0 }; n];
    let mut prev = [0i64; 3];
    for v in &mut g.vertices {
        for k in 0..3 {
            prev[k] += r.svar()?;
            v.position[k] = (prev[k] as f64 / QUANT) as f32;
        }
    }
    let normals = r.take(n * 3)?;
    for (v, nm) in g.vertices.iter_mut().zip(normals.chunks_exact(3)) {
        v.normal = std::array::from_fn(|k| nm[k] as i8 as f32 / 127.0);
    }
    let runs = r.len(6)?;
    let mut at = 0usize;
    for _ in 0..runs {
        let count = r.var()? as usize;
        let element = r.var32()?;
        let color: [u8; 4] = r.arr()?;
        let end = at.checked_add(count).filter(|&e| e <= n).ok_or(CacheError::Corrupt)?;
        for v in &mut g.vertices[at..end] {
            v.element = element;
            v.color = color;
        }
        at = end;
    }
    if at != n {
        return Err(CacheError::Corrupt);
    }
    g.opaque_indices = r.indices()?;
    g.transparent_indices = r.indices()?;
    let nb = r.u32()? as usize;
    if nb != m.elements.len() {
        return Err(CacheError::Corrupt);
    }
    // Hộp bao từng phần tử: tính lại từ đỉnh (giống lúc dựng hình).
    g.element_bounds = vec![Aabb::EMPTY; nb];
    for v in &g.vertices {
        if let Some(b) = g.element_bounds.get_mut(v.element as usize) {
            b.extend(v.position);
        }
    }
    g.bounds = r.aabb()?;
    let n = r.len(4)?;
    g.ranges = (0..n).map(|_| Ok(MeshRange { element: r.var32()?, transparent: r.bool()?, start: r.var32()?, count: r.var32()? })).collect::<Res<_>>()?;
    let n = r.len(8)?;
    g.failures = (0..n).map(|_| Ok((r.u32()?, r.str()?))).collect::<Res<_>>()?;
    let n = r.len(28)?;
    g.grid_lines = (0..n).map(|_| Ok(GridLine { element: r.u32()?, tag: r.str()?, start: r.f32x3()?, end: r.f32x3()? })).collect::<Res<_>>()?;
    if r.at != raw.len() {
        return Err(CacheError::Corrupt);
    }
    validate(&m, &g)?;
    Ok(LoadedModel { model: m, geometry: g })
}

/// Mọi chỉ số trỏ đúng chỗ (phần tử, Pset, đỉnh, đoạn index).
fn validate(m: &IfcModel, g: &ModelGeometry) -> Res<()> {
    let ne = m.elements.len() as u32;
    let np = m.property_sets.len() as u32;
    let el = |i: u32| if i < ne { Ok(()) } else { Err(CacheError::Corrupt) };
    for e in &m.elements {
        e.parent.map_or(Ok(()), el)?;
        e.storey.map_or(Ok(()), el)?;
        e.children.iter().try_for_each(|&c| el(c))?;
        if e.property_sets.iter().any(|&p| p >= np) {
            return Err(CacheError::Corrupt);
        }
    }
    m.roots.iter().chain(&m.storeys).try_for_each(|&i| el(i))?;
    if g.element_bounds.len() != m.elements.len() {
        return Err(CacheError::Corrupt);
    }
    let nv = g.vertices.len() as u32;
    if g.vertices.iter().any(|v| v.element >= ne) || g.opaque_indices.iter().chain(&g.transparent_indices).any(|&i| i >= nv) {
        return Err(CacheError::Corrupt);
    }
    for r in &g.ranges {
        el(r.element)?;
        let len = if r.transparent { g.transparent_indices.len() } else { g.opaque_indices.len() } as u64;
        if r.start as u64 + r.count as u64 > len {
            return Err(CacheError::Corrupt);
        }
    }
    g.failures.iter().try_for_each(|(e, _)| el(*e))?;
    g.grid_lines.iter().try_for_each(|l| el(l.element))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Một phần hình học (worker → trang chính), không làm tròn, không nén
// ---------------------------------------------------------------------------

/// Mã hoá một phần hình học do worker dựng (cùng gốc toạ độ với trang chính). Giữ nguyên
/// độ chính xác; chỉ để chuyển giữa các luồng trong cùng một trình duyệt.
pub fn encode_part(g: &ModelGeometry) -> Vec<u8> {
    let mut w = W(Vec::with_capacity(64 + g.vertices.len() * std::mem::size_of::<Vertex>()));
    w.len(g.vertices.len());
    w.0.extend_from_slice(bytemuck::cast_slice(&g.vertices));
    w.u32s(&g.opaque_indices);
    w.u32s(&g.transparent_indices);
    w.len(g.ranges.len());
    for r in &g.ranges {
        w.u32(r.element);
        w.u8(r.transparent as u8);
        w.u32(r.start);
        w.u32(r.count);
    }
    w.len(g.element_bounds.len());
    for b in &g.element_bounds {
        w.aabb(b);
    }
    w.aabb(&g.bounds);
    w.len(g.failures.len());
    for (e, msg) in &g.failures {
        w.u32(*e);
        w.str(msg);
    }
    w.0
}

/// Giải mã [`encode_part`] của mô hình có `elements` phần tử.
pub fn decode_part(bytes: &[u8], elements: usize) -> Result<ModelGeometry, CacheError> {
    let mut r = R { b: bytes, at: 0 };
    let mut g = ModelGeometry::default();
    let n = r.len(std::mem::size_of::<Vertex>())?;
    let raw = r.take(n * std::mem::size_of::<Vertex>())?;
    // Dữ liệu nhận về có thể không căn lề 4 byte: chép sang mảng đỉnh.
    g.vertices = vec![Vertex { position: [0.0; 3], normal: [0.0; 3], color: [0; 4], element: 0 }; n];
    bytemuck::cast_slice_mut::<Vertex, u8>(&mut g.vertices).copy_from_slice(raw);
    g.opaque_indices = r.u32s()?;
    g.transparent_indices = r.u32s()?;
    let n = r.len(13)?;
    g.ranges = (0..n).map(|_| Ok(MeshRange { element: r.u32()?, transparent: r.bool()?, start: r.u32()?, count: r.u32()? })).collect::<Res<_>>()?;
    let n = r.len(24)?;
    g.element_bounds = (0..n).map(|_| r.aabb()).collect::<Res<_>>()?;
    g.bounds = r.aabb()?;
    let n = r.len(8)?;
    g.failures = (0..n).map(|_| Ok((r.u32()?, r.str()?))).collect::<Res<_>>()?;
    if r.at != bytes.len() || g.element_bounds.len() != elements {
        return Err(CacheError::Corrupt);
    }
    let nv = g.vertices.len() as u32;
    let ne = elements as u32;
    let bad_range = g.ranges.iter().any(|x| {
        let len = if x.transparent { g.transparent_indices.len() } else { g.opaque_indices.len() } as u64;
        x.element >= ne || x.start as u64 + x.count as u64 > len
    });
    if bad_range
        || g.vertices.iter().any(|v| v.element >= ne)
        || g.opaque_indices.iter().chain(&g.transparent_indices).any(|&i| i >= nv)
        || g.failures.iter().any(|(e, _)| *e >= ne)
    {
        return Err(CacheError::Corrupt);
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_matches_fresh_load() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
        let a = crate::load(&std::fs::read(path).unwrap(), &|_| {}).unwrap();
        let bytes = encode(&a.model, &a.geometry);
        let b = decode(&bytes).unwrap();
        // Làm tròn chỉ một lần: mã hoá lại bản đã đọc cho đúng các byte cũ.
        assert_eq!(encode(&b.model, &b.geometry), bytes);
        // Sai lệch toạ độ / pháp tuyến nhỏ.
        for (p, q) in a.geometry.vertices.iter().zip(&b.geometry.vertices) {
            assert_eq!((p.element, p.color), (q.element, q.color));
            for k in 0..3 {
                assert!((p.position[k] - q.position[k]).abs() <= 0.6 / QUANT as f32, "{p:?} {q:?}");
                assert!((p.normal[k] - q.normal[k]).abs() <= 0.01);
            }
        }
        assert_eq!(b.geometry.opaque_indices, a.geometry.opaque_indices);
        assert_eq!(b.geometry.ranges, a.geometry.ranges);
        assert_eq!(b.model.id_to_index, a.model.id_to_index);
        assert_eq!(b.model.elements.len(), a.model.elements.len());
        assert_eq!(b.geometry.triangle_count(), a.geometry.triangle_count());

        // Hỏng / sai phiên bản / cụt: báo lỗi, không panic.
        assert!(matches!(decode(b"xxxx"), Err(CacheError::NotCache)));
        let mut old = bytes.clone();
        old[4..8].copy_from_slice(&999u32.to_le_bytes());
        assert!(matches!(decode(&old), Err(CacheError::Version(999))));
        for cut in [7, 9, bytes.len() / 3, bytes.len() / 2, bytes.len() - 1] {
            assert!(decode(&bytes[..cut]).is_err(), "cắt ở {cut}");
        }
        // Một phần hình học: giữ nguyên từng byte.
        let part = encode_part(&a.geometry);
        let back = decode_part(&part, a.model.elements.len()).unwrap();
        assert_eq!(bytemuck::cast_slice::<Vertex, u8>(&back.vertices), bytemuck::cast_slice::<Vertex, u8>(&a.geometry.vertices));
        assert_eq!((back.opaque_indices, back.ranges), (a.geometry.opaque_indices.clone(), a.geometry.ranges.clone()));
        assert!(decode_part(&part, 1).is_err());
        assert!(decode_part(&part[..part.len() - 1], a.model.elements.len()).is_err());
        // Đỉnh trỏ ra ngoài số phần tử.
        let mut bad = a.geometry.clone();
        bad.vertices[0].element = 1_000_000;
        assert!(decode(&encode(&a.model, &bad)).is_err());
    }
}
