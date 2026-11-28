// Example-local capsule lens. Units mm: 0.25 mm/point, orthographic eye +z.
// Smooth aspheric entrance, flat exit, 12 mm to the already rendered backdrop.
struct U { rect: vec4<f32>, size: vec4<f32>, data: vec4<f32>, mode: vec4<f32> }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var back: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u));
    let ndc = (u.rect.xy + corner * u.rect.zw) / u.size.xy * 2.0 - 1.0;
    return vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
}
fn snell(d: vec3<f32>, n: vec3<f32>, eta: f32) -> vec3<f32> {
    let c = -dot(d,n);
    let k = 1.0 - eta*eta*(1.0-c*c);
    if (c < 0.0 || k < 0.0) { return vec3<f32>(0.0); }
    return normalize(eta*d + (eta*c-sqrt(k))*n);
}
@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let screen = p.xy/u.mode.y;
    let height = abs(u.data.w);
    if (height == 0.0) { discard; }
    let radius = height*0.5;
    let center = u.data.xy + vec2<f32>(clamp(screen.x-u.data.x,radius,u.data.z-radius),radius);
    let q = (screen-center)*0.25;
    let r = radius*0.25;
    let r2 = dot(q,q);
    if (r2 > r*r) { discard; }
    var sample = screen;
    // Negative height is the deterministic identity-reference test mode only.
    if (u.data.w > 0.0) {
        let f = 1.0-r2/(r*r);
        let top = -0.6-2.0*f*f;
        let normal = normalize(vec3<f32>(8.0*q/(r*r)*f,-1.0));
        let inside = snell(vec3<f32>(0.0,0.0,1.0),normal,1.0/1.45);
        let out = snell(inside,vec3<f32>(0.0,0.0,-1.0),1.45);
        if (inside.z <= 0.0 || out.z <= 0.0) { discard; }
        sample = center+(q+inside.xy*(-top/inside.z)+out.xy*(12.0/out.z))/0.25;
    }
    let at = sample*u.mode.y;
    let dims = vec2<f32>(textureDimensions(back));
    if (any(at < vec2<f32>(0.0)) || any(at >= dims)) { discard; }
    return textureLoad(back,vec2<i32>(at),0);
}
