// 用图集最粗一层估计底色，找出原图里的鳞片亮缘。
fn scales(color: vec3<f32>, n: vec3<f32>, v: vec3<f32>, s: f32, relief: f32) -> vec3<f32> {
    // 给白鳞留出反光的余量，保留暗纹和饱和的花色。
    let white = min(color.r, min(color.g, color.b));
    let base = color * (1.0 - 0.18 * smoothstep(0.18, 0.58, white));
    let flank = smoothstep(0.32, 0.46, s) * (1.0 - smoothstep(0.81, 0.96, s));
    let facing = smoothstep(0.12, 0.66, dot(n, v));
    let h = normalize(KEY + v);
    let nh = saturate(dot(n, h));
    let edge = smoothstep(0.01, 0.22, relief);

    // 巡游时鳞缘随入射角明灭。侧身时反光沿弯曲的体侧扫过，亮芯比外圈更窄。
    let sun = smoothstep(0.94, 1.0, nh);
    let glint = exp(-85.0 * (1.0 - nh));
    let offset = s - (0.61 + 0.30 * scene.params.z) + 0.09 * n.y + 0.07 * n.x;
    let band = 1.0 - smoothstep(0.0, 0.18, abs(offset));
    let focus = vec2(offset * 21.0, (n.y - h.y) * 4.2);
    let core = exp(-dot(focus, focus));
    let flash = scene.act.w * smoothstep(0.14, 0.84, nh);
    let shine = sun * (0.02 + 0.21 * edge) + glint * (0.09 + 0.39 * edge);
    let strength = shine + flash * (band * (0.16 + 0.65 * edge) + core * 0.83);
    let silver = mix(vec3(0.86, 0.96, 1.0), base, 0.33 * (1.0 - smoothstep(0.05, 0.56, white)));
    return mix(base, silver, min(flank * facing * strength, 0.98));
}

// 鳞、眼和每片鳍都从同一个品种的图集采样。鳍膜在线性空间预乘，缩小时不留暗边。
@fragment
fn surface(in: VsOut) -> @location(0) vec4<f32> {
    let v = normalize(scene.eye.xyz - in.world);
    let tex = textureSampleBias(atlas, filtered, in.uv, -0.25);
    let fin = in.part >= DORSAL && in.part <= ANAL;
    let facing = dot(in.normal, v);
    var sf: Surface;
    sf.base = tex.rgb / max(tex.a, 0.004);
    sf.normal = normalize(in.normal) * select(-1.0, 1.0, facing >= 0.0);
    sf.coat = sf.normal;
    sf.rough = select(0.45, 0.23, in.part == EYE);
    sf.metal = 0.18 + 0.45 * smoothstep(0.01, 0.19, sf.base.b - sf.base.r);
    sf.sheen = select(0.20, 0.07, fin);
    sf.wet = 0.43;
    if in.part == BODY {
        let head = vec2(in.rest.x, in.rest.y - scene.head.y) * scene.head.x;
        let mouth = abs(head.y + scene.head.z + head.x * scene.head.w);
        let gap = (1.0 - smoothstep(0.002, 0.005, mouth)) * (1.0 - smoothstep(0.028, 0.048, head.x));
        let gill = gill_arc(head.x, head.y);
        let slit = gill_behind(head.x, head.y) * (1.0 - smoothstep(0.0, 0.008, abs(gill)));
        sf.base *= 1.0 - 0.85 * (scene.act.x * gap + scene.act.y * slit);
    }
    // 侧面保留原图的明暗，转身和闪鳞时再增强随水面移动的反光。
    let side_light = select(0.085, 0.18, u32(scene.view.w) == PARADISE);
    let light = side_light + 0.64 * max(scene.view.z, scene.act.w * select(1.0, 0.32, in.part == BODY));
    var color = mix(sf.base, shade(sf, v, 0.50), light);
    if in.part == BODY {
        let coarse = textureSampleLevel(atlas, filtered, in.uv, 5.0).rgb;
        let luma = vec3(0.213, 0.715, 0.072);
        let relief = dot(sf.base - coarse, luma) / (0.08 + dot(coarse, luma));
        color = scales(color, lit(sf.normal), lit(v), in.rest.x, relief);
    }
    var alpha = select(1.0, tex.a, fin);
    if in.part == BARBEL {
        return vec4(shade(sf, v, 0.4), 1.0);
    }
    if in.part == PECTORAL && u32(scene.view.w) == PARADISE {
        alpha *= mix(0.15, 1.0, smoothstep(-0.20, 0.22, facing * sign(in.rest.z)));
    } else if in.part == PECTORAL || (in.part == PELVIC && scene.form.y < 0.5) {
        // 侧面时远侧鳍藏在身后，转身或俯视时，两片鳍都能看见。
        let side = dot(scene.model[2].xyz, normalize(scene.eye.xyz)) * sign(in.rest.z);
        alpha *= smoothstep(-0.95, -0.73, side);
    }
    return vec4(color * alpha, alpha);
}
