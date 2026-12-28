// 鱼图后处理。软件设备局部解析多重采样，影子图横竖各模糊一遍。
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
// x：鱼在源纹理里占用的边长比例
@group(0) @binding(2) var<uniform> used: vec4<f32>;

struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2(f32((i << 1u) & 2u), f32(i & 2u));
    return VsOut(vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}

// 与鱼图的四倍多重采样对应。读取和写回 sRGB 纹理时由纹理格式转换，在线性空间里取平均。
@group(0) @binding(3) var samples4: texture_multisampled_2d<f32>;

@fragment
fn fs_resolve(in: VsOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.pos.xy);
    let a = textureLoad(samples4, px, 0);
    let b = textureLoad(samples4, px, 1);
    let c = textureLoad(samples4, px, 2);
    let d = textureLoad(samples4, px, 3);
    return (a + b + c + d) * 0.25;
}

// 影子图每像素的 uv 步长，以及以像素计的模糊半径。
const STEP = 1.0 / 160.0;
const SIGMA = 3.2;

fn weight(i: i32) -> f32 {
    return exp(-f32(i * i) / (2.0 * SIGMA * SIGMA));
}

@fragment
fn fs_h(in: VsOut) -> @location(0) vec4<f32> {
    var sum = 0.0;
    var total = 0.0;
    var fish = 0.0;
    for (var i = -8; i <= 8; i++) {
        // 源图比影子图大几倍，竖直方向取两点，避免漏掉细鳍。
        let x = in.uv.x + f32(i) * STEP;
        let a = textureSampleLevel(src, samp, vec2(x, in.uv.y - STEP * 0.25) * used.x, 0.0).a;
        let b = textureSampleLevel(src, samp, vec2(x, in.uv.y + STEP * 0.25) * used.x, 0.0).a;
        // 绿通道留一份模糊前的鱼身轮廓，供鼠标命中使用。
        if i == 0 { fish = (a + b) * 0.5; }
        sum += (a + b) * 0.5 * weight(i);
        total += weight(i);
    }
    return vec4(sum / total, fish, 0.0, 1.0);
}

@fragment
fn fs_v(in: VsOut) -> @location(0) vec4<f32> {
    var sum = 0.0;
    var total = 0.0;
    for (var i = -8; i <= 8; i++) {
        sum += textureSampleLevel(src, samp, vec2(in.uv.x, in.uv.y + f32(i) * STEP), 0.0).r * weight(i);
        total += weight(i);
    }
    return vec4(sum / total);
}
