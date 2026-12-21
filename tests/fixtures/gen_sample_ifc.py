"""Sinh file IFC4 mẫu `nha-mau-2-tang.ifc` để test viewer.

Nhà 8 x 6 m, 2 tầng: tường (có cửa đi và cửa sổ khoét lỗ), sàn, cột, mái;
tên tiếng Việt (mã hoá \\X2\\), Property Set, Quantity Set, màu IfcStyledItem.

Chạy:  python tests/fixtures/gen_sample_ifc.py
"""

from __future__ import annotations

import pathlib
import string
import random

random.seed(42)
lines: list[str] = []
counter = 0


def add(entity: str) -> int:
    global counter
    counter += 1
    lines.append(f"#{counter}={entity};")
    return counter


def guid() -> str:
    alphabet = string.digits + string.ascii_uppercase + string.ascii_lowercase + "_$"
    return "".join(random.choice(alphabet) for _ in range(22))


def s(text: str) -> str:
    """Chuỗi STEP; ký tự ngoài ASCII mã hoá \\X2\\HHHH\\X0\\."""
    out = []
    for ch in text:
        if ord(ch) < 128:
            out.append("''" if ch == "'" else ch)
        else:
            out.append(f"\\X2\\{ord(ch):04X}\\X0\\")
    return "'" + "".join(out) + "'"


def f(v: float) -> str:
    r = repr(float(v))
    return r if "e" in r or "E" in r else (r if "." in r else r + ".")


def pt3(x, y, z):
    return add(f"IFCCARTESIANPOINT(({f(x)},{f(y)},{f(z)}))")


def pt2(x, y):
    return add(f"IFCCARTESIANPOINT(({f(x)},{f(y)}))")


# ---------------------------------------------------------------- nền tảng
z_dir = add("IFCDIRECTION((0.,0.,1.))")
x_dir = add("IFCDIRECTION((1.,0.,0.))")
origin = pt3(0, 0, 0)
world = add(f"IFCAXIS2PLACEMENT3D(#{origin},$,$)")
ctx = add(f"IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#{world},$)")
body = add(f"IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#{ctx},$,.MODEL_VIEW.,$)")
u1 = add("IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.)")
u2 = add("IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.)")
u3 = add("IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.)")
units = add(f"IFCUNITASSIGNMENT((#{u1},#{u2},#{u3}))")
project = add(f"IFCPROJECT('{guid()}',$,{s('Dự án mẫu')},$,$,$,$,(#{ctx}),#{units})")


def placement(rel: int | None, x=0.0, y=0.0, z=0.0, xdir: int | None = None) -> int:
    p = pt3(x, y, z)
    ax = add(f"IFCAXIS2PLACEMENT3D(#{p},#{z_dir},#{xdir or x_dir})")
    return add(f"IFCLOCALPLACEMENT({'#' + str(rel) if rel else '$'},#{ax})")


# ---------------------------------------------------------------- màu
def style(name: str, rgb: tuple[float, float, float], transparency: float = 0.0) -> int:
    col = add(f"IFCCOLOURRGB($,{f(rgb[0])},{f(rgb[1])},{f(rgb[2])})")
    shading = add(f"IFCSURFACESTYLESHADING(#{col},{f(transparency)})")
    return add(f"IFCSURFACESTYLE({s(name)},.BOTH.,(#{shading}))")


st_wall = style("Tường gạch", (0.93, 0.90, 0.84))
st_slab = style("Bê tông", (0.66, 0.66, 0.68))
st_col = style("Bê tông cột", (0.55, 0.57, 0.62))
st_glass = style("Kính", (0.45, 0.70, 0.90), 0.6)
st_door = style("Gỗ", (0.60, 0.40, 0.25))
st_roof = style("Ngói", (0.72, 0.30, 0.22))


def extrusion(xdim: float, ydim: float, depth: float, cx: float, cy: float, z0: float = 0.0, st: int | None = None) -> int:
    c = pt2(cx, cy)
    p2 = add(f"IFCAXIS2PLACEMENT2D(#{c},$)")
    prof = add(f"IFCRECTANGLEPROFILEDEF(.AREA.,$,#{p2},{f(xdim)},{f(ydim)})")
    o = pt3(0, 0, z0)
    pos = add(f"IFCAXIS2PLACEMENT3D(#{o},$,$)")
    solid = add(f"IFCEXTRUDEDAREASOLID(#{prof},#{pos},#{z_dir},{f(depth)})")
    if st:
        add(f"IFCSTYLEDITEM(#{solid},(#{st}),$)")
    return solid


def shape(*items: int) -> int:
    rep = add(f"IFCSHAPEREPRESENTATION(#{body},'Body','SweptSolid',({','.join('#' + str(i) for i in items)}))")
    return add(f"IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))")


psets: list[tuple[list[int], int]] = []


def pset(name: str, props: dict[str, str]) -> int:
    ids = [add(f"IFCPROPERTYSINGLEVALUE({s(k)},$,{v},$)") for k, v in props.items()]
    return add(f"IFCPROPERTYSET('{guid()}',$,{s(name)},$,({','.join('#' + str(i) for i in ids)}))")


def qset(name: str, qs: dict[str, tuple[str, float]]) -> int:
    ids = []
    for k, (kind, v) in qs.items():
        ids.append(add(f"IFCQUANTITY{kind}({s(k)},$,$,{f(v)},$)"))
    return add(f"IFCELEMENTQUANTITY('{guid()}',$,{s(name)},$,$,({','.join('#' + str(i) for i in ids)}))")


def attach(objs: list[int], *defs: int) -> None:
    for d in defs:
        add(f"IFCRELDEFINESBYPROPERTIES('{guid()}',$,$,$,({','.join('#' + str(o) for o in objs)}),#{d})")


# ---------------------------------------------------------------- không gian
pl_site = placement(None)
site = add(f"IFCSITE('{guid()}',$,{s('Khu đất')},$,$,#{pl_site},$,$,.ELEMENT.,$,$,$,$,$)")
pl_bldg = placement(pl_site)
bldg = add(f"IFCBUILDING('{guid()}',$,{s('Nhà mẫu 2 tầng')},$,$,#{pl_bldg},$,$,.ELEMENT.,$,$,$)")
H = 3.0
storeys = []
for i in range(2):
    pl = placement(pl_bldg, 0, 0, i * H)
    st = add(f"IFCBUILDINGSTOREY('{guid()}',$,{s(f'Tầng {i + 1}')},$,$,#{pl},$,$,.ELEMENT.,{f(i * H)})")
    storeys.append((st, pl))
add(f"IFCRELAGGREGATES('{guid()}',$,$,$,#{project},(#{site}))")
add(f"IFCRELAGGREGATES('{guid()}',$,$,$,#{site},(#{bldg}))")
add(f"IFCRELAGGREGATES('{guid()}',$,$,$,#{bldg},({','.join('#' + str(x[0]) for x in storeys)}))")

L, W, T = 8.0, 6.0, 0.2
wall_type = add(f"IFCWALLTYPE('{guid()}',$,{s('Tường gạch 200')},$,$,(#{pset('Pset_WallCommon', {'IsExternal': 'IFCBOOLEAN(.T.)', 'ThermalTransmittance': 'IFCTHERMALTRANSMITTANCEMEASURE(1.2)'})}),$,$,$,.STANDARD.)")
wall_ids_all = []

for level, (storey, pl_storey) in enumerate(storeys):
    contained = []
    # Sàn
    pl = placement(pl_storey)
    slab = add(f"IFCSLAB('{guid()}',$,{s(f'Sàn tầng {level + 1}')},$,$,#{pl},#{shape(extrusion(L, W, 0.2, L / 2, W / 2, -0.2, st_slab))},'S-{level + 1}',.FLOOR.)")
    contained.append(slab)
    attach([slab], qset("Qto_SlabBaseQuantities", {"NetArea": ("AREA", L * W), "NetVolume": ("VOLUME", L * W * 0.2)}))

    # Tường: (tên, x, y, dài, hướng)
    walls = [
        ("Tường trục A", L / 2, T / 2, L, False),
        ("Tường trục B", L / 2, W - T / 2, L, False),
        ("Tường trục 1", T / 2, W / 2, W - 2 * T, True),
        ("Tường trục 2", L - T / 2, W / 2, W - 2 * T, True),
    ]
    wall_ids = []
    for name, cx, cy, length, vertical in walls:
        xd, yd = (T, length) if vertical else (length, T)
        pl = placement(pl_storey)
        w = add(f"IFCWALL('{guid()}',$,{s(name)},$,$,#{pl},#{shape(extrusion(xd, yd, H - 0.2, cx, cy, 0, st_wall))},'W',.STANDARD.)")
        wall_ids.append(w)
        contained.append(w)
        attach([w], qset("Qto_WallBaseQuantities", {"Length": ("LENGTH", length), "Height": ("LENGTH", H - 0.2), "Width": ("LENGTH", T)}))
    wall_ids_all += wall_ids

    # Cửa đi (tầng 1, tường A) hoặc cửa sổ (tầng 2, tường B) + lỗ mở
    host = wall_ids[0] if level == 0 else wall_ids[1]
    ow, oh, ox, oy, oz = (1.0, 2.1, 2.0, T / 2, 0.0) if level == 0 else (2.0, 1.2, 4.0, W - T / 2, 0.9)
    pl_open = placement(pl_storey)
    opening = add(f"IFCOPENINGELEMENT('{guid()}',$,'Opening',$,$,#{pl_open},#{shape(extrusion(ow, T * 3, oh, ox, oy, oz))},$,.OPENING.)")
    add(f"IFCRELVOIDSELEMENT('{guid()}',$,$,$,#{host},#{opening})")
    pl_fill = placement(pl_storey)
    if level == 0:
        filler = add(f"IFCDOOR('{guid()}',$,{s('Cửa đi chính')},$,$,#{pl_fill},#{shape(extrusion(ow, 0.05, oh, ox, oy, oz, st_door))},'D1',{f(oh)},{f(ow)},.DOOR.,.SINGLE_SWING_LEFT.,$)")
        attach([filler], pset("Pset_DoorCommon", {"FireRating": "IFCLABEL('EI30')", "IsExternal": "IFCBOOLEAN(.T.)"}))
    else:
        filler = add(f"IFCWINDOW('{guid()}',$,{s('Cửa sổ phòng ngủ')},$,$,#{pl_fill},#{shape(extrusion(ow, 0.02, oh, ox, oy, oz, st_glass))},'S1',{f(oh)},{f(ow)},.WINDOW.,.SINGLE_PANEL.,$)")
        attach([filler], pset("Pset_WindowCommon", {"FireRating": "IFCLABEL('EI60')", "Glazing": "IFCLABEL(" + s("Kính hộp") + ")"}))
    add(f"IFCRELFILLSELEMENT('{guid()}',$,$,$,#{opening},#{filler})")
    contained.append(filler)

    # Cột giữa nhà
    cols = []
    for k, (cx, cy) in enumerate([(2.7, 3.0), (5.3, 3.0)]):
        pl = placement(pl_storey)
        c = add(f"IFCCOLUMN('{guid()}',$,{s(f'Cột C{level + 1}.{k + 1}')},$,$,#{pl},#{shape(extrusion(0.3, 0.3, H - 0.2, cx, cy, 0, st_col))},'C',.COLUMN.)")
        cols.append(c)
        contained.append(c)
    attach(cols, pset("Pset_ColumnCommon", {"LoadBearing": "IFCBOOLEAN(.T.)", "Reference": "IFCIDENTIFIER('C300x300')"}))

    if level == 1:
        pl = placement(pl_storey)
        roof = add(f"IFCROOF('{guid()}',$,{s('Mái bằng')},$,$,#{pl},#{shape(extrusion(L + 0.6, W + 0.6, 0.25, L / 2, W / 2, H - 0.2, st_roof))},'R',.FLAT_ROOF.)")
        contained.append(roof)

    add(f"IFCRELCONTAINEDINSPATIALSTRUCTURE('{guid()}',$,$,$,({','.join('#' + str(c) for c in contained)}),#{storey})")

add(f"IFCRELDEFINESBYTYPE('{guid()}',$,$,$,({','.join('#' + str(w) for w in wall_ids_all)}),#{wall_type})")

header = """ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('ViewDefinition [ReferenceView]'),'2;1');
FILE_NAME('nha-mau-2-tang.ifc','2026-12-21T00:00:00',(''),(''),'ifc-viewer gen_sample_ifc.py','ifc-viewer','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
"""
out = pathlib.Path(__file__).with_name("nha-mau-2-tang.ifc")
out.write_text(header + "\n".join(lines) + "\nENDSEC;\nEND-ISO-10303-21;\n", encoding="ascii", newline="\n")
print(f"wrote {out} ({counter} records)")
