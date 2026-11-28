// Optical units: mm; x/y screen right/down; z increases toward backdrop.
// One logical point = 0.25 mm. Orthographic eye ray travels +z.
struct U { rect: vec4<f32>, size: vec4<f32>, data: vec4<f32>, mode: vec4<f32> }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var back: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u));
    let ndc = (u.rect.xy + corner * u.rect.zw) / u.size.xy * 2.0 - 1.0;
    return vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
}
// Explicit Snell discriminant. A zero vector is no transmission, never sampled.
fn snell(d: vec3<f32>, n: vec3<f32>, eta: f32) -> vec3<f32> {
    let c = -dot(d,n);
    let k = 1.0 - eta*eta*(1.0-c*c);
    if (c < 0.0 || k < 0.0) { return vec3<f32>(0.0); }
    return normalize(eta*d + (eta*c-sqrt(k))*n);
}
@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let screen = p.xy/u.mode.y;
    let q = (screen-u.data.xy)*0.25;
    let r2 = dot(q,q);
    if (r2 > 32.0*32.0) { discard; }
    var sample = screen;
    if (u.data.z != 1.0) {
        let f = 1.0-r2/(32.0*32.0);
        let top = -3.0-12.0*f*f;
        let slope = 48.0*q/(32.0*32.0)*f;
        let n = normalize(vec3<f32>(slope,-1.0));
        let inside = snell(vec3<f32>(0.0,0.0,1.0),n,1.0/u.data.z);
        if (inside.z <= 0.0) { return vec4<f32>(0.0,0.0,0.0,1.0); }
        let bottom = q+inside.xy*(-top/inside.z);
        if (dot(bottom,bottom) > 32.0*32.0) { return vec4<f32>(0.0,0.0,0.0,1.0); }
        let out = snell(inside,vec3<f32>(0.0,0.0,-1.0),u.data.z);
        if (out.z <= 0.0) { return vec4<f32>(0.0,0.0,0.0,1.0); }
        sample = u.data.xy+(bottom+out.xy*(30.0/out.z))/0.25;
    }
    let at = sample*u.mode.y;
    // Backdrop is the visible RNDR scene panel, not an invented edge repeat.
    if (sample.x < 30.0 || sample.x >= 1070.0 || sample.y < 130.0 || sample.y >= 650.0) {
        return vec4<f32>(0.0,0.0,0.0,1.0);
    }
    let dims = vec2<f32>(textureDimensions(back));
    if (any(at < vec2<f32>(0.0)) || any(at >= dims)) { return vec4<f32>(0.0,0.0,0.0,1.0); }
    return textureLoad(back,vec2<i32>(at),0);
}
