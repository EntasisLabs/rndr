struct U { rect: vec4<f32>, size: vec4<f32> }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var back: texture_2d<f32>;
@group(0) @binding(2) var sections: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i:u32) -> @builtin(position) vec4<f32> {
    let corner=vec2<f32>(f32(i&1u),f32((i>>1u)&1u));
    let ndc=(u.rect.xy+corner*u.rect.zw)/u.size.xy*2.0-1.0;
    return vec4<f32>(ndc.x,-ndc.y,0.0,1.0);
}
fn cross2(a:vec2<f32>,b:vec2<f32>)->f32 {return a.x*b.y-a.y*b.x;}
fn edge(a:vec2<f32>,b:vec2<f32>,p:vec2<f32>)->f32 {
    return cross2(b-a,p-a)/max(length(b-a),0.0001);
}
// Finite raised-cosine transverse profile. Exact traced face cross-sections
// bound the segment, not an arbitrary screen-space blur. AA is one device pixel.
fn tube(p:vec2<f32>,a:vec4<f32>,b:vec4<f32>,aa:f32,range:vec2<f32>)->f32 {
    let top=edge(a.xy,b.xy,p);
    let bottom=edge(b.zw,a.zw,p);
    let width=top+bottom;
    if (width<0.000001) {return 0.0;}
    let longitudinal=min(edge(a.zw,a.xy,p),edge(b.xy,b.zw,p));
    let coverage=clamp(longitudinal/aa+0.5,0.0,1.0);
    let t=mix(range.x,range.y,clamp(top/width,0.0,1.0));
    let profile=pow(sin(3.14159265*t),2.0);
    return coverage*clamp(min(top,bottom)/aa+0.5,0.0,1.0)*profile*6.0*(range.y-range.x)/width;
}
fn decode(c:vec3<f32>)->vec3<f32> {
    return select(c/12.92,pow((c+0.055)/1.055,vec3<f32>(2.4)),c>vec3<f32>(0.04045));
}
fn encode(c:vec3<f32>)->vec3<f32> {
    return select(c*12.92,1.055*pow(c,vec3<f32>(1.0/2.4))-0.055,c>vec3<f32>(0.0031308));
}
@fragment fn fs(@builtin(position) at:vec4<f32>)->@location(0) vec4<f32> {
    let p=at.xy/u.size.z;
    if (p.x<109.0 || p.x>938.0 || p.y<120.0 || p.y>650.0) {discard;}
    let aa=1.0/u.size.z;
    var energy=vec3<f32>(0.0);
    for (var i=0;i<i32(textureDimensions(sections).y);i=i+1) {
        let a=textureLoad(sections,vec2<i32>(0,i),0);
        let b=textureLoad(sections,vec2<i32>(1,i),0);
        let c=textureLoad(sections,vec2<i32>(2,i),0);
        let d=textureLoad(sections,vec2<i32>(3,i),0);
        let spectral=textureLoad(sections,vec2<i32>(4,i),0);
        let rgb=spectral.rgb;
        let power=textureLoad(sections,vec2<i32>(5,i),0);
        let range=vec2<f32>(power.w,spectral.w);
        if (p.x<900.0) {
            // Artificial side-scatter visibility; not receiver irradiance.
            let density=tube(p,a,b,aa,range)+power.y*tube(p,b,c,aa,range)+power.z*tube(p,c,d,aa,range);
            energy+=rgb*density*0.85;
        } else {
            let width=d.w-d.y;
            if (width>0.000001 && power.z>0.0) {
                let t=mix(range.x,range.y,clamp((p.y-d.y)/width,0.0,1.0));
                let profile=pow(sin(3.14159265*t),2.0)*clamp(min(p.y-d.y,d.w-p.y)/aa+0.5,0.0,1.0);
                energy+=rgb*profile*(6.0*(range.y-range.x)/width)*power.z*3.0;
            }
        }
    }
    if (max(energy.r,max(energy.g,energy.b))<0.00001) {discard;}
    // Hardware sRGB texture sampling/render attachment conversions already do
    // the transfer on the usual path. Explicit transfer only for UNORM fallback.
    var background=textureLoad(back,vec2<i32>(at.xy),0).rgb;
    if (u.size.w<0.5) {background=decode(background);}
    var result=clamp(background+energy,vec3<f32>(0.0),vec3<f32>(1.0));
    if (u.size.w<0.5) {result=encode(result);}
    return vec4<f32>(result,1.0);
}
