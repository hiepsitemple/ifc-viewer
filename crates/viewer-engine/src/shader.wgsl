// Shader mô hình IFC.
// Chạy được trên WebGPU, WebGL2 (wgpu GLES) và native: không dùng storage buffer,
// trạng thái từng phần tử đọc từ một texture RGBA8, 2 texel/phần tử:
//   texel 2i:   R = hiện, G = đang chọn, B = trong suốt (nhìn xuyên), A = độ đục khi trong suốt
//   texel 2i+1: RGB = màu ghi đè (sRGB), A = có ghi đè màu

struct Globals {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // 6 mặt cắt: giữ phần có dot(n, p) + w >= 0
    planes: array<vec4<f32>, 6>,
    // x: số mặt cắt, y, z: chưa dùng
    params: vec4<u32>,
    highlight: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var state_tex: texture_2d<f32>;

const STATE_WIDTH: u32 = 1024u;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) element: u32,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    // x: đang chọn (0/1), y: trong suốt (0/1), z: độ đục khi trong suốt
    @location(3) @interpolate(flat) flags: vec4<f32>,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    let k = v.element * 2u;
    let st = textureLoad(state_tex, vec2<i32>(i32(k % STATE_WIDTH), i32(k / STATE_WIDTH)), 0);
    let k2 = k + 1u;
    let custom = textureLoad(state_tex, vec2<i32>(i32(k2 % STATE_WIDTH), i32(k2 / STATE_WIDTH)), 0);
    if (st.r < 0.5) {
        // Ẩn: đẩy đỉnh ra ngoài khối nhìn → tam giác bị loại.
        out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.world = vec3<f32>(0.0);
        out.normal = vec3<f32>(0.0, 0.0, 1.0);
        out.color = vec4<f32>(0.0);
        out.flags = vec4<f32>(0.0);
        return out;
    }
    out.clip = g.view_proj * vec4<f32>(v.position, 1.0);
    out.world = v.position;
    out.normal = v.normal;
    out.color = v.color;
    if (custom.a > 0.5) {
        out.color = vec4<f32>(custom.rgb, v.color.a);
    }
    // Phần tử đang chọn luôn đục để nổi lên khi các phần khác trong suốt.
    var ghost = 0.0;
    if (st.g < 0.5 && st.b > 0.5) {
        ghost = 1.0;
    }
    out.flags = vec4<f32>(st.g, ghost, st.a, custom.a);
    return out;
}

fn clipped(p: vec3<f32>) -> bool {
    let n = g.params.x;
    for (var i = 0u; i < 6u; i = i + 1u) {
        if (i < n && dot(g.planes[i].xyz, p) + g.planes[i].w < 0.0) {
            return true;
        }
    }
    return false;
}

fn shade(in: VertexOut, front: bool) -> vec4<f32> {
    // Màu đỉnh là sRGB → tính sáng trong không gian tuyến tính.
    var base = pow(in.color.rgb, vec3<f32>(2.2));
    var alpha = in.color.a;
    if (in.flags.x > 0.5) {
        // Phần tử có màu tuỳ chỉnh: tô sáng nhẹ để vẫn thấy màu đã chọn.
        base = mix(base, g.highlight.rgb, select(0.65, 0.3, in.flags.w > 0.5));
        alpha = max(alpha, 0.85);
    }
    var n = normalize(in.normal);
    if (!front) {
        n = -n;
    }
    let view_dir = normalize(g.eye.xyz - in.world);
    // Đèn gắn camera + đèn trời bán cầu.
    let head = max(dot(n, view_dir), 0.0);
    let sky = 0.5 + 0.5 * n.z;
    let light = 0.30 + 0.55 * head + 0.25 * sky;
    let lit = base * light;
    // Trả về giá trị gamma: egui coi texture là sRGB.
    return vec4<f32>(pow(lit, vec3<f32>(1.0 / 2.2)), alpha);
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (clipped(in.world) || in.flags.y > 0.5) {
        discard;
    }
    let c = shade(in, front);
    return vec4<f32>(c.rgb, 1.0);
}

@fragment
fn fs_transparent(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (clipped(in.world)) {
        discard;
    }
    let c = shade(in, front);
    if (in.flags.y > 0.5) {
        return vec4<f32>(c.rgb, min(c.a, in.flags.z));
    }
    return c;
}

// Phần tử đục được làm trong suốt: vẽ lại index đục ở lượt trong suốt.
@fragment
fn fs_ghost(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (clipped(in.world) || in.flags.y < 0.5) {
        discard;
    }
    if (in.flags.z < 0.004) {
        discard;
    }
    let c = shade(in, front);
    return vec4<f32>(c.rgb, in.flags.z);
}
