struct Scene {
    view_proj: mat4x4<f32>,
    model: mat4x4<f32>,
    // w 为转弯时身体的弯曲度，正值向左
    eye: vec4<f32>,
    // 身体波相位、胸鳍张开度、闪鳞光带位置、摆幅
    params: vec4<f32>,
    // 胸鳍转轴（右侧），w 为脊柱采样总长
    pivot: vec4<f32>,
    // 灯光随镜头转过的角度 (cos, sin)，俯视程度（观侧为 0，观背接近 1），以及花色编号
    view: vec4<f32>,
    // 头部细节的换算：缩放、高低，口裂的高度和倾斜
    head: vec4<f32>,
    // 单片尾鳍为 1、双尾为 0，腹鳍是否各有一张贴图、保留，鳍的柔软程度
    form: vec4<f32>,
    // 胸鳍划水的相位和力度，长鳍收拢的程度，从背上看时单片尾鳍侧转的角度
    swim: vec4<f32>,
    // 嘴张开的程度，鳃盖张开的程度，各鳍撑开的程度，鳞片反光增强的程度
    act: vec4<f32>,
    // 脊柱上的点 x, y, z
    spine: array<vec4<f32>, 33>,
    // 脊柱的方向：水平偏转角、上扬角、扭转角
    turns: array<vec4<f32>, 33>,
};
@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var filtered: sampler;

const PARADISE = 11u;
const BETTA = 14u;
const ANGELFISH = 20u;

const BODY = 0u; const EYE = 1u; const BARBEL = 2u; const DORSAL = 3u;
const TAIL = 4u; const PECTORAL = 5u; const PELVIC = 6u; const ANAL = 7u;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) part: f32,
    // 背鳍和臀鳍上这一点离鳍根多高，朝上为正
    @location(4) lift: f32,
    @location(5) tex: vec2<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) rest: vec3<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) part: u32,
};

// 尾柄过渡到尾鳍的程度。双尾的尾柄是圆的，不会变扁。
fn stem(s: f32) -> f32 {
    return smoothstep(0.86, 0.975, s) * scene.form.x;
}

// 从背上看时尾鳍侧转的角度，两叶因此向左右展开，而不是只剩一条线。
fn fan() -> f32 {
    return scene.view.z * scene.swim.w * scene.form.x;
}

fn rotate(v: vec3<f32>, axis: vec3<f32>, angle: f32) -> vec3<f32> {
    let c = cos(angle);
    return v * c + cross(axis, v) * sin(angle) + axis * dot(axis, v) * (1.0 - c);
}

// 脊柱上某处的朝向，三列依次为：指向尾部、向上、向右。
fn frame(turn: vec4<f32>) -> mat3x3<f32> {
    let a = vec2(cos(turn.x), sin(turn.x));
    let r = vec2(cos(turn.y), sin(turn.y));
    let t = vec2(cos(turn.z), sin(turn.z));
    let back = vec3(-r.x * a.x, r.y, r.x * a.y);
    let up = vec3(r.y * a.x, r.x, -r.y * a.y);
    let right = vec3(a.y, 0.0, a.x);
    // 与 roll 同向：正值时上缘倒向右侧。
    return mat3x3(back, up * t.x + right * t.y, right * t.x - up * t.y);
}

// 张嘴时吻部一处挪多少：下颌向下、向前，上唇只略向前。口裂的位置与片元一致。
fn jaw(s: f32, y: f32) -> vec3<f32> {
    let k = scene.head.x;
    let hs = s * k;
    let lower = 1.0 - smoothstep(-0.0035, 0.0035, (y - scene.head.y) * k + scene.head.z + hs * scene.head.w);
    let ahead = 1.0 - smoothstep(0.0, 0.062, hs);
    let drop = lower * (1.0 - smoothstep(0.012, 0.085, hs));
    return vec3(-(0.005 + 0.004 * lower) * ahead, -0.024 * drop, 0.0) * scene.act.x / k;
}

// 须根处的挪动，weight 是须根随下颌走的程度。
fn jaw_at(weight: f32) -> vec3<f32> {
    return vec3(-0.008, -0.022 * weight, 0.0) * scene.act.x / scene.head.x;
}

// 鳃盖后缘的弧线，负值在盖内。坐标按锦鲤的头。
fn gill_arc(hs: f32, hy: f32) -> f32 {
    return length(vec2(hs - 0.120, (hy + 0.012) * 0.92)) - 0.088;
}

// 弧线上只有朝后的一段是鳃盖缘。
fn gill_behind(hs: f32, hy: f32) -> f32 {
    return smoothstep(0.118, 0.165, hs) * smoothstep(-0.112, -0.080, hy) * (1.0 - smoothstep(0.030, 0.076, hy));
}

@vertex
fn vs(in: VsIn) -> VsOut {
    let part = u32(in.part);
    let phase = scene.params.x;
    var p = in.pos;
    var n = in.normal;

    // 鳍的附加运动，根部不动，越靠梢部越大。
    let reach = in.uv.x;
    let kind = u32(scene.view.w);
    let flow = min(1.0, scene.params.w);
    let flex = reach * reach * flow;
    let soft = scene.form.w;
    // 各鳍额外撑开多少，略负时是垂下来。
    let flare = scene.act.z;
    if part == PECTORAL {
        let side = sign(p.z);
        let pivot = scene.pivot.xyz * vec3(1.0, 1.0, side);
        // 张开度带动整片鳍前后开合，再叠加缓慢划水。
        // 转弯时内侧张开刹车，外侧收拢。
        let open = clamp(scene.params.y - side * scene.eye.w * 0.65, 0.0, 1.2);
        let flap = side * 0.20 * sin(phase + side * 0.6);
        // 停下来或慢游时两侧交替划水：向后推，翻腕，再向前收。
        let oar = scene.swim.x + select(3.1416, 0.0, side > 0.0);
        let row = scene.swim.y;
        // 胸鳍绕鳃盖下的根部向外划，静止时对应原图姿势。
        let push = side * (0.50 - open) * 0.26 + 0.20 * side * row * sin(oar);
        let beat = -side * (0.30 * (open - 0.50) + 0.33 * row * (1.0 + cos(oar - 0.9 * reach))) + flap * 0.52 * flow;
        p = rotate(rotate(p - pivot, vec3(0.0, 1.0, 0.0), push), vec3(1.0, 0.0, 0.0), beat) + pivot;
        n = rotate(rotate(n, vec3(0.0, 1.0, 0.0), push), vec3(1.0, 0.0, 0.0), beat);
        if kind != PARADISE {
            // 从上方看，向两侧摊开胸鳍，保持鳍根不动。
            let spread = -side * 0.74 * scene.view.z;
            p = rotate(p - pivot, vec3(1.0, 0.0, 0.0), spread) + pivot;
            n = rotate(n, vec3(1.0, 0.0, 0.0), spread);
        }
        p.y += 0.009 * flex * sin(phase - 1.2 - in.uv.y * 2.0);
    } else if part == PELVIC {
        p.z += sign(p.z) * 0.014 * flex * sin(phase + 0.8);
        let drift = soft * 0.040 * flex * sin(phase - 2.6 * in.uv.x + sign(p.z) * 0.7);
        if kind == PARADISE || kind == BETTA || kind == ANGELFISH {
            // 腹鳍向下垂，水流将末端向后推，左右两根细丝错开摆动。
            p.x += 0.5 * drift + 0.092 * scene.swim.z * flex;
        } else {
            p.y += drift;
        }
        p += vec3(-0.006, -0.030, sign(p.z) * 0.050) * in.uv.x * flare;
    } else if part == DORSAL || part == ANAL {
        // 撑开时鳍条竖高、立直，根部不动。
        let lift = in.lift * (1.0 + (0.30 + 0.34 * min(soft, 1.2)) * flare);
        p.y += lift - in.lift;
        p.x -= (0.18 + 0.36 * min(soft, 1.2)) * abs(in.lift) * flare;
        // 后缘更软；转弯时鳍梢被水推向外侧。
        p.z += (0.010 + 0.016 * in.uv.y) * flex * sin(phase - p.x * 9.0);
        p.z += 0.014 * flex * scene.eye.w;
        // 越高的鳍，梢部越软。
        p.z += soft * (0.030 + 0.16 * abs(in.lift)) * flex * sin(phase - 1.8 * in.uv.x - 3.0 * in.uv.y);
        // 从侧面看，鳍的外缘也有一道波往后传。
        let ripple = soft * min(abs(in.lift), 0.22) * in.uv.x * sin(phase - 8.0 * p.x) * flow;
        p.y += 0.15 * sign(in.lift) * ripple;
        p.x += 0.12 * soft * min(abs(in.lift), 0.22) * in.uv.x * cos(phase - 8.0 * p.x) * flow;
        // 游快时长鳍顺着水流向后伏下，停下来再张开。
        let fold = scene.swim.z * soft * 0.80 * (0.35 + 0.65 * in.uv.x);
        p.x += abs(lift) * sin(fold);
        p.y -= lift * (1.0 - cos(fold));
        // 从背上看，鳍略微倒向一边，不会只剩一条线。
        if part == DORSAL {
            let tall = smoothstep(-0.12, 0.22, in.uv.y) * (1.0 - 0.85 * smoothstep(0.25, 1.0, in.uv.y));
            p.z += scene.view.z * 0.018 * in.uv.x * tall * (1.0 + 0.4 * sin(phase * 0.5));
        }
    } else if part == BARBEL {
        // 须随水轻轻飘，根部跟着嘴唇走。
        p.y += 0.004 * flex * sin(phase + 1.0);
        p.z += sign(p.z) * 0.005 * flex * sin(phase * 0.5 + 0.6);
        p += jaw_at(in.lift);
    } else if part == TAIL {
        let single = scene.form.x > 0.5;
        if single {
            // 单尾的上下两叶错开摆动。
            let lobe = in.uv.y * 2.0 - 1.0;
            p.z -= 0.050 * (1.0 - scene.view.z) * scene.params.w * flex * lobe * lobe * cos(phase - 6.9);
            p.z += 0.010 * flex * sin(phase * 2.0 + lobe * 4.0);
            p.z += 0.026 * flex * lobe * (0.6 + 0.4 * sin(phase - 5.5));
        }
        // 双尾靠近中缝的鳍条一起摆，两侧逐渐张合。
        let side = select(clamp(in.pos.z / 0.14, -1.0, 1.0), 1.0, single);
        // 长尾鳍像薄纱一样，一波一波往梢部传。
        p.y *= 1.0 - 0.22 * soft * scene.swim.z * smoothstep(0.1, 0.7, reach);
        // 梢部比中段更晚跟上，鳍面因此是弯的，不是一整块板。
        p.y += soft * 0.030 * flex * reach * sin(phase - 4.2 * reach + 5.0 * in.uv.y);
        p.y += soft * 0.036 * flex * sin(phase - 2.2 * reach + 2.4 * in.uv.y);
        p.z += soft * 0.030 * flex * side * sin(phase - 1.1 - 2.2 * reach + 1.6 * in.uv.y);
        let wide = flare * smoothstep(0.0, 0.6, reach);
        if single {
            // 单尾上下张开。
            p.y *= 1.0 + (0.26 + 0.24 * min(soft, 1.2)) * wide;
        } else {
            // 双尾左右分得更开，侧面看也略微展高。
            p.z *= 1.0 + 0.36 * wide;
            let root = 0.040 - 0.075 * in.uv.y;
            p.y = root + (p.y - root) * (1.0 + 0.14 * wide);
        }
        p = rotate(p, vec3(1.0, 0.0, 0.0), fan());
        n = rotate(n, vec3(1.0, 0.0, 0.0), fan());
    } else if part == BODY {
        let hs = in.uv.x * scene.head.x;
        let hy = (in.pos.y - scene.head.y) * scene.head.x;
        let arc = gill_arc(hs, hy);
        // 鳃盖越靠后缘翘得越高，缘外的皮肤不动。
        let flap = gill_behind(hs, hy) * smoothstep(-0.050, -0.002, arc) * (1.0 - smoothstep(0.0, 0.011, arc));
        // 按这一处的半宽放大，瘦鱼不会像戴了个领子。
        p.z *= 1.0 + 0.16 * scene.act.y * flap;
        p += jaw(in.uv.x, in.pos.y);
        // 尾柄渐渐变成扁平的鳍根，明暗与尾鳍一致，看不出接缝。
        n = normalize(mix(n, vec3(0.0, 0.0, select(1.0, -1.0, p.z < 0.0)), stem(p.x)));
        // 尾柄跟着尾鳍一起扭过去，从背上看也是宽宽地接上。
        let twist = fan() * smoothstep(0.80, 0.97, p.x);
        p = rotate(p, vec3(1.0, 0.0, 0.0), twist);
        n = rotate(n, vec3(1.0, 0.0, 0.0), twist);
    }

    let last = 32.0;
    let f = clamp(p.x / scene.pivot.w, 0.0, 1.0) * last;
    let i = min(u32(f), 31u);
    let sp = mix(scene.spine[i], scene.spine[i + 1u], f - f32(i)).xyz;
    let turn = mix(scene.turns[i], scene.turns[i + 1u], f - f32(i));
    let axes = frame(turn);
    // 吻端之前的须和特别长的尾鳍沿切线延伸。
    var local = sp + axes * vec3(min(p.x, 0.0) + max(p.x - scene.pivot.w, 0.0), p.y, p.z);
    var normal = axes * n;
    if part == TAIL {
        // 侧展的尾鳍不能在自己的平面里弯，否则内侧那一叶会挤成尖角。从背上看时改为整片顺着尾柄摆。
        let k = clamp(0.98 / scene.pivot.w, 0.0, 1.0) * last;
        let root = mix(scene.spine[u32(k)], scene.spine[u32(k) + 1u], fract(k)).xyz;
        var aim = mix(scene.turns[u32(k)], scene.turns[u32(k) + 1u], fract(k));
        if scene.form.x < 0.5 {
            // 双尾绕同一根尾柄摆。左右两翼互为镜像，按尾柄的实际朝向先画远侧。
            aim.x *= 0.70;
            let rigid = frame(aim);
            let right = (scene.model * vec4(rigid[2], 0.0)).xyz;
            let eye = scene.eye.xyz - (scene.model * vec4(root, 1.0)).xyz;
            if dot(right, eye) > 0.0 {
                p.z = -p.z;
                n.z = -n.z;
            }
            local = root + rigid * vec3(p.x - 0.98, p.y, p.z);
            normal = rigid * n;
        } else {
            let rigid = frame(aim);
            let stiff = 0.85 * max(scene.view.z, 0.0) * smoothstep(0.95, 1.10, p.x);
            local = mix(local, root + rigid * vec3(p.x - 0.98, p.y, p.z), stiff);
            normal = normalize(mix(normal, rigid * n, stiff));
        }
    }

    var out: VsOut;
    let world = scene.model * vec4(local, 1.0);
    out.clip = scene.view_proj * world;
    out.world = world.xyz;
    out.normal = (scene.model * vec4(normal, 0.0)).xyz;
    out.rest = in.pos;
    out.uv = in.tex;
    out.part = part;
    return out;
}

struct Surface { base: vec3<f32>, normal: vec3<f32>, coat: vec3<f32>, rough: f32, sheen: f32, wet: f32,
    // 黑色部分的多少（在深色窗口上要靠边缘的微光看清），以及金属光泽。
    ink: f32, metal: f32 };

const KEY = vec3<f32>(0.313, 0.833, 0.457);

// 换算到灯光所在的坐标。观侧时不变；观背时灯光跟着镜头转，光仍从画面上方来。
fn lit(d: vec3<f32>) -> vec3<f32> {
    let c = scene.view.x;
    let s = scene.view.y;
    return vec3(d.x, d.y * c - d.z * s, d.z * c + d.y * s);
}

fn shade(sf: Surface, eye: vec3<f32>, wrap: f32) -> vec3<f32> {
    let n = lit(sf.normal);
    let v = lit(eye);
    // 上限也要截断：浮点误差可能让它略大于 1，使下面 pow 的底数为负。
    let nv = clamp(dot(n, v), 0.02, 1.0);
    let sky = n.y * 0.5 + 0.5;
    // 腹部有水下的反光，偏冷但不发灰。
    let ambient = mix(vec3(0.24, 0.29, 0.37), vec3(0.56, 0.59, 0.63), smoothstep(0.05, 0.85, sky));
    let key = max((dot(n, KEY) + wrap) / (1.0 + wrap), 0.0);
    let fill = max(dot(n, vec3(-0.55, 0.10, 0.83)), 0.0);
    // 金属光泽：明暗对比更强，反光带着鱼身的颜色。
    let tint = mix(vec3(1.0), sf.base * 1.7, sf.metal);
    var c = sf.base * (ambient * (1.0 - 0.18 * sf.metal) + vec3(0.55, 0.51, 0.45) * key + vec3(0.13, 0.15, 0.18) * fill);

    // 湿润的高光：一个锐利的主光点，加一片柔和的天光反射。
    let h = normalize(KEY + v);
    let a2 = pow(sf.rough, 4.0);
    let nh = max(dot(n, h), 0.0);
    let dd = nh * nh * (a2 - 1.0) + 1.0;
    let fresnel = 0.04 + 0.96 * pow(1.0 - nv, 5.0);
    let gleam = clamp(scene.act.w, 0.0, 1.0);
    c += tint * (1.0 + 0.8 * sf.metal) * (1.0 + 0.8 * gleam) * vec3(1.0, 0.97, 0.92) * min(a2 / (3.1416 * dd * dd) * 0.032, 0.6) * key * sf.sheen * sf.wet;
    // 水膜：背脊上一片柔和的天光，随转身流动。
    let refl = reflect(-v, lit(sf.coat));
    let across = dot(normalize(refl.yz + vec2(0.0, 1e-4)), vec2(0.77, 0.64));
    let along = 1.0 - smoothstep(0.55, 0.95, abs(refl.x));
    let strip = smoothstep(0.62, 1.0, across) * 0.07 + smoothstep(0.88, 1.0, across) * 0.13 * sf.wet;
    c += tint * (1.0 + 1.2 * sf.metal) * vec3(0.95, 0.98, 1.0) * strip * along * sf.sheen;
    c += vec3(0.80, 0.90, 1.0) * smoothstep(0.55, 0.98, refl.y) * fresnel * 0.4 * sf.sheen;
    // 轮廓处略收暗，白鱼在白色窗口上才看得清边界。
    let contour = 1.0 - smoothstep(0.0, 0.62, nv);
    c *= mix(vec3(1.0), vec3(0.40, 0.48, 0.60), contour * sf.sheen);
    // 墨色在深色窗口上会消失，边缘留一圈冷色的微光。
    c += vec3(0.085, 0.105, 0.140) * smoothstep(0.35, 1.0, contour) * sf.ink;
    // 背光、天光和反射叠加后缓缓压入显示范围，亮部仍能分出鳞心与鳞缝。
    let over = max(c - 0.64, vec3(0.0));
    return min(c, vec3(0.64)) + 0.36 * (1.0 - exp(-over / 0.36));
}
