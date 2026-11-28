// Shared with glass_math.rs: exact ellipsoid UNION, analytical normals, Fresnel,
// depth-first split tree. No interior interface in an overlap. Units = points.
struct U { rect:vec4<f32>, size:vec4<f32>, radii:vec4<f32>, c0:vec4<f32>, c1:vec4<f32>, lamp:vec4<f32>, settings:vec4<f32>, mode:vec4<f32> }
@group(0) @binding(0) var<uniform> u:U;
@group(0) @binding(1) var back:texture_2d<f32>;
@group(0) @binding(2) var energy:texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i:u32)->@builtin(position) vec4<f32> {
    let corner=vec2<f32>(f32(i&1u),f32((i>>1u)&1u));
    let ndc=(u.rect.xy+corner*u.rect.zw)/u.size.xy*2.0-1.0;
    return vec4<f32>(ndc.x,-ndc.y,0.0,1.0);
}
struct Hit {p:vec3<f32>,n:vec3<f32>,t:f32}
fn hit(o:vec3<f32>,d:vec3<f32>)->Hit {
    // (entry, exit, entry body, exit body). Merge before classifying medium.
    // Same 0.001-point self-hit/contact resolution as the CPU implementation.
    var spans:array<vec4<f32>,2>;
    var count=0u;
    for(var i=0u;i<2u;i++) {
        if(i==1u && u.settings.z==0.0) {break;}
        let center=select(u.c0.xyz,u.c1.xyz,i==1u);
        let q=(o-center)/u.radii.xyz;let v=d/u.radii.xyz;
        let a=dot(v,v);let mid=-dot(q,v)/a;
        let closest=q+v*mid;let radial=1.0-dot(closest,closest);
        // Shared f32 tangency roundoff band, not a silhouette offset.
        if(radial<=1e-6) {continue;}
        let half=sqrt(radial/a);
        spans[count]=vec4<f32>(mid-half,mid+half,f32(i),f32(i));
        count+=1u;
    }
    if(count==2u) {
        if(spans[1].x<spans[0].x) {let swap=spans[0];spans[0]=spans[1];spans[1]=swap;}
        if(spans[1].x<=spans[0].y+0.001) {
            if(spans[1].y>spans[0].y) {spans[0].y=spans[1].y;spans[0].w=spans[1].w;}
            count=1u;
        }
    }
    for(var i=0u;i<count;i++) {
        let entry=spans[i].x>0.001;
        let t=select(spans[i].y,spans[i].x,entry);
        let body=select(spans[i].w,spans[i].z,entry);
        if(t>0.001) {
            let p=o+d*t;let center=select(u.c0.xyz,u.c1.xyz,body==1.0);
            return Hit(p,normalize((p-center)/(u.radii.xyz*u.radii.xyz)),t);
        }
    }
    return Hit(vec3<f32>(0.0),vec3<f32>(0.0),1e20);
}
struct Split {reflected:vec3<f32>,transmitted:vec3<f32>,r:f32,tir:bool}
fn split(d:vec3<f32>,n:vec3<f32>,n1:f32,n2:f32)->Split {
    let c=clamp(-dot(d,n),0.0,1.0);let refl=normalize(d+2.0*c*n);
    if(n1==n2) {return Split(refl,d,0.0,false);}
    let eta=n1/n2;let k=1.0-eta*eta*(1.0-c*c);
    if(k<0.0) {return Split(refl,vec3<f32>(0.0),1.0,true);}
    let ct=sqrt(k);let rs=(n1*c-n2*ct)/(n1*c+n2*ct);let rp=(n2*c-n1*ct)/(n2*c+n1*ct);
    return Split(refl,normalize(eta*d+(eta*c-ct)*n),clamp((rs*rs+rp*rp)*0.5,0.0,1.0),false);
}
fn irradiance(p:vec2<f32>)->f32 {
    let q=(p-vec2<f32>(30.0,130.0))/5.0-0.5;
    let base=vec2<i32>(floor(q));let f=fract(q);
    var value=0.0;
    for(var y=0;y<2;y++) {for(var x=0;x<2;x++) {
        let at=base+vec2<i32>(x,y);
        if(any(at<vec2<i32>(0)) || any(at>=vec2<i32>(208,104))) {continue;}
        let w=select(1.0-f.x,f.x,x==1)*select(1.0-f.y,f.y,y==1);
        value+=textureLoad(energy,at,0).x*w;
    }}
    return value;
}
fn receiver(p:vec2<f32>)->vec3<f32> {
    if(any(p<vec2<f32>(30.0,140.0)) || any(p>=vec2<f32>(1070.0,640.0))) {return vec3<f32>(0.012,0.02,0.03);}
    let at=vec2<i32>(p*u.mode.x);
    let b=textureLoad(back,at,0).rgb;
    let e=irradiance(p)*u.mode.z;
    // Declared display exposure; the spatial shape comes ONLY from forward rays.
    return b+vec3<f32>(1.0,0.72,0.32)*(1.0-exp(-e*0.9));
}
fn environment(o:vec3<f32>,d:vec3<f32>)->vec3<f32> {
    // Angular window strip, not a rim mask. Reflected direction is the lookup.
    let az=atan2(d.x,-d.z);let el=asin(clamp(d.y,-1.0,1.0));
    let strip=(1.0-smoothstep(0.10,0.14,abs(el+0.26)))*(1.0-smoothstep(0.65,0.72,abs(az-0.3)));
    let mullion=select(1.0,0.12,abs(az-0.08)<0.025 || abs(az-0.5)<0.025);
    var color=mix(vec3<f32>(0.025,0.045,0.07),vec3<f32>(0.18,0.24,0.31),clamp(-d.y*0.5+0.5,0.0,1.0));
    color+=vec3<f32>(2.7,3.0,3.2)*strip*mullion;
    // Finite angular lamp disk, with the exact same center as the forward bundle.
    let v=u.lamp.xyz-o;let t=dot(v,d);
    if(t>0.0) {
        let distance=length(v-d*t);
        color+=vec3<f32>(12.0,8.0,3.0)*(1.0-smoothstep(u.lamp.w*0.8,u.lamp.w,distance));
    }
    return color*u.mode.y;
}
struct Ray {o:vec3<f32>,d:vec3<f32>,power:f32,depth:u32}
@fragment fn fs(@builtin(position) p:vec4<f32>)->@location(0) vec4<f32> {
    let screen=p.xy/u.mode.x;
    if(any(screen<vec2<f32>(30.0,140.0)) || any(screen>=vec2<f32>(1070.0,640.0))) {discard;}
    // Equal indices remove the boundary, not just its Fresnel term.
    if(u.settings.x==1.0) {return vec4<f32>(receiver(screen),1.0);}
    var stack:array<Ray,8>;
    stack[0]=Ray(vec3<f32>(screen,-300.0),vec3<f32>(0.0,0.0,1.0),1.0,0u);
    var count=1u;var color=vec3<f32>(0.0);
    for(var step=0u;step<127u;step++) {
        if(count==0u) {break;}
        count-=1u;let ray=stack[count];let h=hit(ray.o,ray.d);
        if(h.t>1e19) {
            if(ray.d.z>0.00001 && ray.o.z<180.0) {
                let q=ray.o+ray.d*((180.0-ray.o.z)/ray.d.z);
                color+=receiver(q.xy)*ray.power;
            } else {color+=environment(ray.o,ray.d)*ray.power;}
            continue;
        }
        // A bounded path is not TIR: cutoff power is recorded by the CPU debug.
        if(ray.depth>=u32(u.settings.y)) {continue;}
        let exiting=dot(ray.d,h.n)>0.0;
        let n=select(h.n,-h.n,exiting);
        let f=split(ray.d,n,select(1.0,u.settings.x,exiting),select(u.settings.x,1.0,exiting));
        if(f.r>0.0) {stack[count]=Ray(h.p,f.reflected,ray.power*f.r,ray.depth+1u);count+=1u;}
        if(!f.tir && f.r<1.0) {stack[count]=Ray(h.p,f.transmitted,ray.power*(1.0-f.r),ray.depth+1u);count+=1u;}
    }
    return vec4<f32>(color,1.0);
}
