// One live backdrop, bounded declarative rounded participants. Foreground is rendered AFTER this pass.
struct Surface { rect: vec4<f32>, extra: vec4<f32> }
struct U { rect: vec4<f32>, size: vec4<f32>, material: vec4<f32>, shape:vec4<f32>, optics:vec4<f32>, absorption:vec4<f32>, light:vec4<f32>, surfaces: array<Surface,16> }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var back: texture_2d<f32>;
@group(0) @binding(2) var smp: sampler;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vs_position(i);
}
fn vs_position(i: u32) -> vec4<f32> {
    let corner = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u));
    let ndc = (u.rect.xy + corner * u.rect.zw) / u.size.xy * 2.0 - 1.0;
    return vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
}
@vertex fn vs_blur(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    if (u.optics.w < 0.0) { return vs_position(i); }
    let corner = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u));
    let ndc = corner * 2.0 - 1.0;
    return vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
}
fn read_at(p: vec2<f32>) -> vec3<f32> {
    let uv=clamp(p*u.size.z,vec2<f32>(0.5),u.size.xy-vec2<f32>(0.5))/u.size.xy;
    return textureSampleLevel(back,smp,uv,0.0).rgb;
}
fn gaussian(p: vec2<f32>, axis: vec2<f32>) -> vec3<f32> {
    let sigma=select(2.5+6.5*clamp(u.material.x+u.absorption.w*0.3,0.0,1.0), max(0.1,6.0*u.absorption.w),u.optics.w>=0.0);
    let radius = i32(min(20.0, ceil(3.5*sigma)));
    let limit = select(20, radius, u.optics.w>=0.0);
    var color=vec3<f32>(0.0);
    var weight=0.0;
    for (var j=-limit; j<=limit; j=j+1) {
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
    let sdf = composed(local);
    if (sdf*u.size.z>0.5) {discard;}
    // Differentiate the final field, not the winning participant: no internal rim.
    let e=0.01;
    let g=vec2<f32>(composed(local+vec2<f32>(e,0.0))-composed(local-vec2<f32>(e,0.0)),composed(local+vec2<f32>(0.0,e))-composed(local-vec2<f32>(0.0,e)));
    let gradient=g/(2.0*e);
    // Every participant uses the shared geometry/transport path.
    if (u.material.w>0.5) {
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
    let ior=select(u.optics.x,1.0,u.material.w==2.0 || u.material.w==3.0);
    let path=bevel_transport(distance_px,gradient,shape,ior,u.optics.y*u.size.z);
    if (u.optics.w >= 0.0) {
        let sample=screen+clamp(path.offset/u.size.z,vec2<f32>(-64.0),vec2<f32>(64.0));
        var body=read_at(sample);
        if (u.absorption.w>0.0) { body=gaussian(sample,vec2<f32>(0.0,1.0)); }
        let attenuation=beer_lambert(u.absorption.xyz,path.length/u.size.z);
        let color=body*attenuation*(1.0-path.reflectance)+glass_environment(path.reflected)*path.reflectance;
        let alpha=coverage*u.optics.w;
        return vec4<f32>(color*alpha,alpha);
    }
    var sample=screen;
    var reflected=vec3<f32>(0.0);
    var transmission=1.0;
    // Mode 3: independently bypass both interfaces, retaining material/coverage.
    if (u.material.w!=3.0) {
        sample+=clamp(path.offset/u.size.z,vec2<f32>(-64.0),vec2<f32>(64.0));
        transmission=1.0-path.reflectance;
        reflected=environment(path.reflected)*path.reflectance;
    }
    let strength=clamp(u.material.x,0.0,1.0);
    let tint=mix(vec3<f32>(0.88,0.90,0.94),vec3<f32>(0.009,0.012,0.018),u.material.y);
    let blurred=gaussian(sample,vec2<f32>(0.0,1.0));
    let base=0.34+strength*0.34;
    let luminance=dot(blurred,vec3<f32>(0.2126,0.7152,0.0722));
    // Adapt the quiet center to support the independent light/dark foreground.
    // No readback: each fragment evaluates its live linear-light backdrop.
    let adaptation=select(clamp((0.65-luminance)/0.65,0.0,0.8),clamp((luminance-0.12)/max(luminance,0.001),0.0,0.86),u.material.y>0.5);
    let body=mix(blurred,tint,max(base,adaptation));
    let path_length=clamp(path.length/u.size.z,0.0,128.0);
    let attenuation=beer_lambert(u.absorption.xyz,path_length);
    var color=body*attenuation*transmission+reflected;
    if (u.light.w>0.5) { color=tint; }

    return vec4<f32>(color*coverage,coverage);
}
fn studio_sky(d:vec3<f32>)->vec3<f32> {
    let sky=clamp(0.5-0.5*d.y,0.0,1.0);
    return mix(vec3<f32>(0.025,0.035,0.05),vec3<f32>(0.55,0.65,0.8),sky*sky);
}
fn glass_environment(d:vec3<f32>)->vec3<f32> {
    // Declarative glass reflects a broad strip of light along the surface horizon,
    // not a small spot overhead that resolves as a second, inset contour. Look
    // up the strip by reflected direction; neither coverage nor transport changes.
    let light=normalize(u.light.xyz);
    let horizontal=length(light.xy);
    let facing=dot(d.xy,light.xy)/max(length(d.xy)*horizontal,1e-5);
    let along_strip=pow(clamp(facing,0.0,1.0),mix(6.0,2.0,u.absorption.w));
    let grazing=smoothstep(-0.42,0.0,d.z);
    let source=0.9*horizontal*along_strip*grazing;
    return (studio_sky(d)+vec3<f32>(source))*u.optics.z;
}
fn environment(d:vec3<f32>)->vec3<f32> {
    // Preserve the authored point-source response for the optical effect slots.
    let source=pow(max(0.0,dot(normalize(d),normalize(u.light.xyz))),mix(64.0,3.0,u.absorption.w));
    return (studio_sky(d)+vec3<f32>(2.0)*source)*u.optics.z;
}

fn rounded_distance(p:vec2<f32>,s:Surface)->f32 {
    let q=abs(p-s.rect.xy-s.rect.zw*0.5)-s.rect.zw*0.5+vec2<f32>(s.extra.x);
    return length(max(q,vec2<f32>(0.0)))+min(max(q.x,q.y),0.0)-s.extra.x;
}
fn composed(p:vec2<f32>)->f32 {
    var d=10000.0;
    for(var i=0u;i<u32(u.size.w);i=i+1u) {
        if(u.surfaces[i].extra.y<0.5) {continue;}
        let b=rounded_distance(p,u.surfaces[i]);
        let k=clamp(u.shape.w,0.0,32.0);
        if(k>0.0) {let h=clamp(0.5+0.5*(b-d)/k,0.0,1.0); d=mix(b,d,h)-k*h*(1.0-h);}
        else {d=min(d,b);}
    }
    return d;
}
