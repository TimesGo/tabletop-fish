// 在全屏窗口上依次画影子、鱼和气泡；涟漪在鱼的后面，从上方看时在鱼上面。输出为 sRGB 编码后的预乘颜色。
struct Place {
    // 窗口大小（像素）
    view: vec2<f32>,
    // 小图左上角（像素，相对窗口）
    tile: vec2<f32>,
    shadow_offset: vec2<f32>,
    shadow_alpha: f32,
    // 小图边长（像素），纹理可能比它大
    size: f32,
    opacity: f32,
    food_radius: f32,
    food_xy: vec2<f32>,
};
@group(0) @binding(0) var<uniform> place: Place;
@group(1) @binding(0) var fish: texture_2d<f32>;
@group(1) @binding(1) var shadow: texture_2d<f32>;
@group(1) @binding(2) var samp: sampler;

struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) alpha: f32 };

fn corner(i: u32) -> vec2<f32> {
    return vec2(f32(i & 1u), f32(i >> 1u));
}

fn to_clip(px: vec2<f32>) -> vec4<f32> {
    let p = px / place.view;
    return vec4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
}

@vertex
fn vs_shadow(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = corner(i);
    return VsOut(to_clip(place.tile + place.shadow_offset + uv * place.size), uv, place.shadow_alpha * place.opacity);
}

@fragment
fn fs_shadow(in: VsOut) -> @location(0) vec4<f32> {
    let a = textureSampleLevel(shadow, samp, in.uv, 0.0).r * in.alpha;
    return vec4(vec3(0.03, 0.06, 0.12) * a, a);
}

@vertex
fn vs_fish(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = corner(i);
    return VsOut(to_clip(place.tile + uv * place.size), uv, place.opacity);
}

fn encode_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3(0.0031308));
}

@fragment
fn fs_fish(in: VsOut) -> @location(0) vec4<f32> {
    // 与屏幕像素一一对应，不需要过滤。
    let c = textureLoad(fish, vec2<i32>(in.uv * place.size), 0);
    if c.a <= 0.0 { return vec4(0.0); }
    // 系统在 sRGB 编码空间里合成，所以先还原颜色、编码，再重新乘 alpha，否则边缘会发亮。
    return vec4(encode_srgb(saturate(c.rgb / c.a)) * c.a, c.a) * in.alpha;
}

// 一颗沉水饲料，浅色中心和深色外缘在两种桌面底色上都容易辨认。
@vertex
fn vs_pellet(@builtin(vertex_index) i: u32) -> VsOut {
    let p = corner(i) * 2.0 - 1.0;
    let r = place.food_radius;
    return VsOut(to_clip(place.food_xy + p * (r + 1.0)), p * (1.0 + 1.0 / r), place.opacity);
}

@fragment
fn fs_pellet(in: VsOut) -> @location(0) vec4<f32> {
    let d = length(in.uv);
    let aa = fwidth(d);
    let a = in.alpha * (1.0 - smoothstep(1.0 - aa, 1.0 + aa * 0.5, d));
    let light = 1.0 - smoothstep(0.0, 1.25, length(in.uv + vec2(0.24, 0.28)));
    let core = mix(vec3(0.72, 0.29, 0.07), vec3(1.0, 0.83, 0.37), light);
    let c = mix(core, vec3(0.33, 0.12, 0.03), smoothstep(0.65, 1.0, d));
    return vec4(c * a, a);
}

// 气泡：中心 xy、半径（像素）、不透明度
@vertex
fn vs_bubble(@builtin(vertex_index) i: u32, @location(0) b: vec4<f32>) -> VsOut {
    let p = corner(i) * 2.0 - 1.0;
    // 多留一像素给边缘抗锯齿。
    let grow = 1.0 + 1.0 / b.z;
    return VsOut(to_clip(b.xy + p * b.z * grow), p * grow, b.w);
}

@fragment
fn fs_bubble(in: VsOut) -> @location(0) vec4<f32> {
    let d = length(in.uv);
    let aa = fwidth(d);
    let disk = 1.0 - smoothstep(1.0 - aa, 1.0 + aa * 0.5, d);
    // 薄膜：中间几乎透明，边缘一圈较实。左上迎光，右下偏蓝，深浅背景上都能看见。
    let rim = smoothstep(0.50, 0.98, d);
    let lit = smoothstep(-0.7, 0.9, dot(in.uv, vec2(-0.50, -0.86)));
    let color = mix(vec3(0.36, 0.58, 0.74), vec3(0.90, 0.97, 1.0), lit);
    var a = 0.10 + 0.62 * rim * rim;
    let glint = 1.0 - smoothstep(0.13, 0.26 + aa, length(in.uv - vec2(-0.36, -0.42)));
    a = mix(a, 0.95, glint);
    a *= disk * in.alpha;
    // 高光不到纯白，白底上也不溢出。
    return vec4(mix(color, vec3(0.97, 0.985, 1.0), glint) * a, a);
}

struct RippleOut {
    @builtin(position) pos: vec4<f32>,
    // 以最外圈半径为 1 的水面坐标
    @location(0) at: vec2<f32>,
    // x 不透明度，y 从落水到消失的进度
    @location(1) state: vec2<f32>,
};

// 涟漪：中心 xy、半径（像素）、压扁程度；不透明度、进度。
@vertex
fn vs_ripple(@builtin(vertex_index) i: u32, @location(0) shape: vec4<f32>, @location(1) state: vec4<f32>) -> RippleOut {
    let p = corner(i) * 2.0 - 1.0;
    let size = vec2(shape.z, shape.z * shape.w);
    // 多留一像素给边缘抗锯齿。
    let grow = 1.0 + 1.0 / size;
    return RippleOut(to_clip(shape.xy + p * size * grow), p * grow, state.xy);
}

// 波长，以最外圈半径为 1。
const WAVE = 0.22;

@fragment
fn fs_ripple(in: RippleOut) -> @location(0) vec4<f32> {
    let d = length(in.at);
    let dir = in.at / max(d, 1e-4);
    let toward = dot(dir, vec2(-0.55, -0.83));
    // 外圈跑得快，内圈间距更密。扰动随传播减弱，最外沿仍然收在半径内。
    let depth = 1.0 - d;
    let drift = dir.x * dir.y * (dir.x - dir.y) * (1.0 - in.state.y);
    let k = depth * (0.80 + 0.30 * depth + 0.065 * drift) / WAVE;
    // 刚落水时只有两道，随后里面又荡出一两道。
    let count = 2.2 + 1.8 * smoothstep(0.0, 0.45, in.state.y);
    // 最外一道还淡，第二道最清楚，再往里渐渐平复。
    let ring = smoothstep(0.0, 1.1, k) * (1.0 - smoothstep(count - 1.2, count, k));
    let height = sin(k * 6.2831853) * ring;
    // 波长接近像素时淡出，免得闪烁。
    let sharp = 1.0 - smoothstep(0.20, 0.45, fwidth(k));
    // 光从左上来，迎光的一侧更亮，背光的一侧更暗。
    let slope = cos(k * 6.2831853) * ring;
    // 斜着掠过水面的光只照亮部分波弧，亮弧随水面起伏移动。
    let side = dot(dir, vec2(0.83, -0.55));
    let glancing = smoothstep(0.22, 0.84, abs(toward + 0.48 * side * sin(k * 2.6 + in.state.y * 4.0)));
    let tone = clamp(0.81 * height + 0.90 * slope * toward, -1.0, 1.0);
    let lit = smoothstep(-0.35, 0.35, tone);
    let color = mix(vec3(0.16, 0.33, 0.47), vec3(0.86, 0.95, 1.0), lit);
    let a = pow(abs(tone), 1.35) * mix(0.72, 0.64, lit) * mix(0.18, 1.0, glancing) * in.state.x * sharp * (1.0 - smoothstep(0.96, 1.0, d));
    return vec4(color * a, a);
}
