// One live backdrop, four rounded surfaces. Foreground is rendered AFTER this pass.
struct Surface { rect: vec4<f32>, extra: vec4<f32> }
struct U { rect: vec4<f32>, size: vec4<f32>, material: vec4<f32>, shape:vec4<f32>, optics:vec4<f32>, surfaces: array<Surface,4> }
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
    var surface_index = 0u;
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
            surface_index=i;
            if (length(outside)>0.001) { gradient=normalize(outside)*sign(q); }
            else if (d.x>d.y) { gradient=vec2<f32>(sign(q.x),0.0); }
            else { gradient=vec2<f32>(0.0,sign(q.y)); }
        }
    }
    // Only Sound is converted. Other surfaces retain the original exact material.
    if (surface_index==0u && u.material.w>0.5) {
        return optical(screen, sdf*u.size.z, gradient);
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

// Shape parameters in logical points, converted together to physical pixels.
// Height z=-h(d), h=base+depth*(2t-t²), t=clamp(-sdf/width,0,1).
// The same rounded SDF drives both dh/dd normals and one-device-pixel coverage.
fn optical(screen:vec2<f32>, distance_px:f32, gradient:vec2<f32>)->vec4<f32> {
    let coverage=clamp(0.5-distance_px,0.0,1.0);
    if (coverage<=0.0) {discard;}
    let shape=u.shape.xyz*u.size.z; // bevel width, rise, base
    let ior=select(u.optics.x,1.0,u.material.w==2.0);
    var sample=screen;
    var reflected=vec3<f32>(0.0);
    var transmission=1.0;
    // Mode 3: independently bypass both interfaces, retaining material/coverage.
    if (u.material.w!=3.0) {
        let path=bevel_transport(distance_px,gradient,shape,ior,u.optics.y*u.size.z);
        sample+=path.offset/u.size.z;
        transmission=1.0-path.reflectance;
        reflected=environment(path.reflected)*path.reflectance;
    }
    let strength=clamp(u.material.x,0.0,1.0);
    let tint=mix(vec3<f32>(0.88,0.90,0.94),vec3<f32>(0.009,0.012,0.018),u.material.y);
    let body=mix(gaussian(sample,vec2<f32>(0.0,1.0)),tint,0.34+strength*0.34);
    let color=body*transmission+reflected;
    return vec4<f32>(color*coverage,coverage);
}
fn environment(d:vec3<f32>)->vec3<f32> {
    // Declared broad studio sky, looked up by reflected ray direction. No rim mask.
    let sky=clamp(0.5-0.5*d.y,0.0,1.0);
    return mix(vec3<f32>(0.025,0.035,0.05),vec3<f32>(0.55,0.65,0.8),sky*sky)*u.optics.z;
}
