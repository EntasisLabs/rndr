// One live backdrop, bounded declarative rounded participants. Foreground is rendered AFTER this pass.
struct Surface { rect: vec4<f32>, extra: vec4<f32> }
struct U { rect: vec4<f32>, size: vec4<f32>, material: vec4<f32>, shape:vec4<f32>, optics:vec4<f32>, absorption:vec4<f32>, light:vec4<f32>, surfaces: array<Surface,16> }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var back: texture_2d<f32>;
@group(0) @binding(2) var smp: sampler;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // Declarative glass casts a shadow beyond its silhouette; grow the quad to cover it.
    return vs_position(i, select(0.0, shadow_extent()*u.size.z, declarative()));
}
fn vs_position(i: u32, margin: f32) -> vec4<f32> {
    let corner = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u));
    let p = u.rect.xy - vec2<f32>(margin) + corner * (u.rect.zw + vec2<f32>(2.0*margin));
    let ndc = p / u.size.xy * 2.0 - 1.0;
    return vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
}
// Node material (MaterialOp) rather than an application effect slot.
fn declarative()->bool { return u.optics.w >= 0.0 && u.material.w > 0.5; }
@vertex fn vs_blur(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    if (u.optics.w < 0.0) { return vs_position(i, 0.0); }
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
    if (declarative()) { return node_glass(screen, local, sdf); }
    if (sdf*u.size.z>0.5) {discard;}
    let gradient=field_gradient(local);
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

// Differentiate the final field, not the winning participant: no internal rim.
fn field_gradient(local:vec2<f32>)->vec2<f32> {
    let e=0.01;
    let g=vec2<f32>(composed(local+vec2<f32>(e,0.0))-composed(local-vec2<f32>(e,0.0)),composed(local+vec2<f32>(0.0,e))-composed(local-vec2<f32>(0.0,e)));
    return g/(2.0*e);
}

// Glass on an ordinary UI node: a slab with a rounded edge floating
// `elevation` above the live backdrop. Reflections see the surrounding scene
// under a broad ambient floor; the rounded lip at the silhouette returns light
// trapped in the slab, strongest on the edge facing the studio key and weaker
// on the far edge where it exits. Around the silhouette, the backdrop receives
// the shadow of the light the slab removes (reflection, absorption, and the
// edge bending light off its footprint). UI content under the slab emits its
// own light, so it is seen through the slab without that shadow. Lossless
// index-matched glass therefore has no rim and casts no shadow.
fn node_glass(screen:vec2<f32>, local:vec2<f32>, sdf:f32)->vec4<f32> {
    let distance_px=sdf*u.size.z;
    let coverage=clamp(0.5-distance_px,0.0,1.0);
    let opacity=u.optics.w;
    let shade=shadow(local);
    if (coverage<=0.0) {
        if (shade*opacity<=0.0) {discard;}
        return vec4<f32>(0.0,0.0,0.0,shade*opacity);
    }
    let gradient=field_gradient(local);
    let shape=u.shape.xyz*u.size.z; // bevel width, rise, base
    let path=slab_transport(distance_px,gradient,shape,u.optics.x,u.optics.y*u.size.z);
    let offset=clamp(path.offset/u.size.z,vec2<f32>(-64.0),vec2<f32>(64.0));
    var body=read_at(screen+offset);
    if (u.absorption.w>0.0) { body=gaussian(screen+offset,vec2<f32>(0.0,1.0)); }
    let attenuation=beer_lambert(u.absorption.xyz,path.length/u.size.z);
    let reflected=mix(body,vec3<f32>(1.0),ambient_light());
    var color=body*attenuation*(1.0-path.reflectance)+reflected*path.reflectance;
    // Rounded lip, one round-over radius wide at the silhouette.
    let lip_px=clamp(0.3*shape.y,u.size.z,2.0*u.size.z);
    let lip=pow(1.0-smoothstep(0.0,lip_px,-distance_px),2.0);
    let piped=lip*clamp((u.optics.x-1.0)*2.0,0.0,1.0)*0.85;
    color=mix(color,vec3<f32>(1.0),piped*key_light(gradient/max(length(gradient),1e-4)));
    let alpha=coverage*opacity;
    // Antialiased silhouette: glass over the shadowed backdrop.
    return vec4<f32>(color*alpha,alpha+shade*opacity*(1.0-coverage));
}

// Studio light returned toward the viewer, 0..1, scaled by exposure.
fn ambient_light()->f32 { return clamp(0.3*u.optics.z,0.0,1.0); }
// At an edge with outward unit direction `g`: the ambient floor, the key where
// the edge faces the source, and a weaker exit glow opposite it.
fn key_light(g:vec2<f32>)->f32 {
    let l=normalize(u.light.xyz);
    let facing=dot(g,l.xy/max(length(l.xy),1e-4));
    let key=pow(max(facing,0.0),2.0);
    let exit=pow(max(-facing,0.0),3.0);
    return clamp(ambient_light()+(0.7*key+0.3*exit)*u.optics.z,0.0,1.0);
}

// Where light from the environment source lands on the backdrop, relative to
// the slab, in logical points. Grazing light is bounded to one elevation.
fn shadow_offset()->vec2<f32> {
    let l=normalize(u.light.xyz);
    let o=-l.xy/max(-l.z,0.35)*u.optics.y*0.5;
    let n=length(o);
    return select(o,o*u.optics.y/n,n>u.optics.y);
}
// Penumbra grows with the gap between slab and backdrop.
fn shadow_softness()->f32 { return 0.75+u.optics.y*0.25; }
// Mirrors OpticalMaterial::shadow_reach: |offset| <= elevation, two penumbrae, AA.
fn shadow_extent()->f32 { return 1.5*u.optics.y+2.5; }
// Darkening of the backdrop at `q` (logical, slab-local) from the light the slab removes.
fn shadow(q:vec2<f32>)->f32 {
    let s=composed(q-shadow_offset());
    let soft=shadow_softness();
    let footprint=1.0-smoothstep(-soft,soft,s);
    // Planar slab: two interface reflections and bulk absorption.
    let r0=pow((u.optics.x-1.0)/(u.optics.x+1.0),2.0);
    let t=beer_lambert(u.absorption.xyz,u.shape.z+u.shape.y);
    let planar=1.0-(1.0-r0)*(1.0-r0)*dot(t,vec3<f32>(1.0/3.0));
    // Curved edge: light crossing the bevel is bent off the footprint.
    let w=max(u.shape.x,0.25);
    let ring=smoothstep(-w-soft,-0.3*w,s)*(1.0-smoothstep(-0.5*soft,soft,s));
    let bend=clamp((u.optics.x-1.0)*2.0,0.0,1.0);
    let lost=clamp(footprint*planar+ring*bend*0.6,0.0,1.0);
    return lost*clamp(u.optics.z,0.0,1.0)*0.5;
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
