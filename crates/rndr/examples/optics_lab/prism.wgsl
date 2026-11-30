struct U { rect: vec4<f32>, size: vec4<f32>, screen_a:vec4<f32>, screen_b:vec4<f32>, bundles:vec4<f32> }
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

// Exact inverse affine map on a projected planar receiver cell. Four corners
// come from actual 3D ray intersections; no wavelength-to-pixel color painting.
fn quad(p:vec2<f32>,a:vec4<f32>,b:vec4<f32>,aa:f32)->f32 {
    let e=a.zw-a.xy; let f=b.xy-a.xy;
    let det=cross2(e,f);
    if (abs(det)<0.000001) {return 0.0;}
    let d=p-a.xy;
    let uv=vec2<f32>(cross2(d,f),cross2(e,d))/det;
    let distances=min(uv,1.0-uv)*vec2<f32>(abs(det)/max(length(f),0.001),abs(det)/max(length(e),0.001));
    return clamp(min(distances.x,distances.y)/aa+0.5,0.0,1.0);
}
fn middle(a:vec4<f32>,b:vec4<f32>)->vec4<f32> {return (a+b)*0.5;}
fn section(column:i32,i:i32)->vec4<f32> {
    let columns=i32(u.bundles.y);
    return textureLoad(sections,vec2<i32>((i%columns)*10+column,i/columns),0);
}
@fragment fn fs(@builtin(position) at:vec4<f32>)->@location(0) vec4<f32> {
    let p=at.xy/u.size.z;
    if (p.y<90.0 || p.y>650.0) {discard;}
    let aa=1.0/u.size.z;
    // CPU-projected corners of the actual fixed receiver. Camera is on the
    // source-facing side: incoming paths lie in front of this plane.
    let on_screen=quad(p,u.screen_a,u.screen_b,aa);
    var energy=vec3<f32>(0.0);
    for (var i=0;i<i32(u.bundles.x);i=i+1) {
        let a=section(0,i);
        let az=section(1,i);
        let b=section(2,i);
        let bz=section(3,i);
        let c=section(4,i);
        let cz=section(5,i);
        let d=section(6,i);
        let dz=section(7,i);
        let spectral=section(8,i);
        let power=section(9,i);
        {
            let range=vec2<f32>(0.0,1.0);
            let density=tube(p,middle(a,az),middle(b,bz),aa,range)+power.x*tube(p,middle(b,bz),middle(c,cz),aa,range)+power.y*tube(p,middle(c,cz),middle(d,dz),aa,range);
            energy+=spectral.rgb*density*0.85*spectral.w;
        }
        if (on_screen>0.0 && power.y>0.0) {
            // source area / real screen-local area is the receiver Jacobian. The
            // constant display exposure is fixed across wavelengths and poses.
            energy+=spectral.rgb*quad(p,d,dz,aa)*(power.w/max(power.z,0.001))*power.y*3.0;
        }
    }
    if (max(energy.r,max(energy.g,energy.b))<0.00001) {discard;}
    var background=textureLoad(back,vec2<i32>(at.xy),0).rgb;
    if (u.size.w<0.5) {background=decode(background);}
    var result=clamp(background+energy,vec3<f32>(0.0),vec3<f32>(1.0));
    if (u.size.w<0.5) {result=encode(result);}
    return vec4<f32>(result,1.0);
}
