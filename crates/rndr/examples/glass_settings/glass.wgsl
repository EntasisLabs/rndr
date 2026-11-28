// One live backdrop, four rounded surfaces. Foreground is rendered AFTER this pass.
struct Surface { rect: vec4<f32>, extra: vec4<f32> }
struct U { rect: vec4<f32>, size: vec4<f32>, material: vec4<f32>, surfaces: array<Surface,4> }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var back: texture_2d<f32>;
@group(0) @binding(2) var smp: sampler;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u));
    let ndc = (u.rect.xy + corner * u.rect.zw) / u.size.xy * 2.0 - 1.0;
    return vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
}
fn read_at(p: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(back,smp,p*u.size.z/u.size.xy,0.0).rgb;
}
fn gaussian(p: vec2<f32>, axis: vec2<f32>) -> vec3<f32> {
    let sigma=2.5+6.5*clamp(u.material.x,0.0,1.0);
    var color=vec3<f32>(0.0);
    var weight=0.0;
    for (var j=-20; j<=20; j=j+1) {
        let offset=f32(j);
        let k=exp(-0.5*offset*offset/(sigma*sigma));
        color+=read_at(p+axis*offset)*k;
        weight+=k;
    }
    return color/weight;
}
@fragment fn fs_blur(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(gaussian(pixel.xy/u.size.z,vec2<f32>(1.0,0.0)),1.0);
}
@fragment fn fs(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    if (u.material.w < 0.0) { discard; } // no-effect reference
    let screen = pixel.xy/u.size.z;
    let local = screen-u.rect.xy/u.size.z;
    var sdf = 10000.0;
    var gradient = vec2<f32>(0.0);
    for (var i=0u; i<u32(u.size.w); i=i+1u) {
        if (i==3u && u.material.z < 0.5) { continue; }
        let s = u.surfaces[i];
        let q = local-s.rect.xy-s.rect.zw*0.5;
        let d = abs(q)-s.rect.zw*0.5+vec2<f32>(s.extra.x);
        let outside = max(d,vec2<f32>(0.0));
        let dist = length(outside)+min(max(d.x,d.y),0.0)-s.extra.x;
        if (dist < sdf) {
            sdf=dist;
            if (length(outside)>0.001) { gradient=normalize(outside)*sign(q); }
            else if (d.x>d.y) { gradient=vec2<f32>(sign(q.x),0.0); }
            else { gradient=vec2<f32>(0.0,sign(q.y)); }
        }
    }
    if (sdf > 0.0) { discard; }
    let strength=clamp(u.material.x,0.0,1.0);
    let dark=u.material.y;
    // Edge-biased displacement falls to zero within 18pt, leaving the center quiet.
    let edge=1.0-smoothstep(0.0,18.0,-sdf);
    let sample=screen-gradient*edge*(3.8-1.6*strength);
    // Horizontal Gaussian was rendered into the shared intermediate first.
    // Both axes use contiguous logical-point samples, avoiding sparse text ghosts.
    var color=gaussian(sample,vec2<f32>(0.0,1.0));
    let tint=mix(vec3<f32>(0.88,0.90,0.94),vec3<f32>(0.009,0.012,0.018),dark);
    color=mix(color,tint,0.34+strength*0.34);
    let rim=(1.0-smoothstep(0.0,1.3,-sdf))*(0.13+0.09*max(0.0,-gradient.y));
    color=mix(color,vec3<f32>(1.0),rim);
    return vec4<f32>(color,1.0);
}
