// Pure shared shallow-bevel transport. ALL lengths are physical pixels.
// Kept independent of the widget, blur/tint, scene uniforms and foreground.
struct BevelTransport { offset:vec2<f32>, reflected:vec3<f32>, reflectance:f32, length:f32 }
fn bevel_transport(distance_px:f32, gradient:vec2<f32>, shape:vec3<f32>, ior:f32, receiver_gap:f32)->BevelTransport {
    let t=clamp(-distance_px/shape.x,0.0,1.0);
    let height=shape.z+shape.y*(2.0*t-t*t);
    let n=bevel_normal(distance_px,gradient,shape);
    let eye=vec3<f32>(0.0,0.0,1.0);
    let front=split(eye,n,1.0,ior);
    let inside=snell(eye,n,1.0/ior);
    let exit=split(inside,vec3<f32>(0.0,0.0,-1.0),ior,1.0);
    if (!exit.tir && inside.z>0.0 && exit.transmitted.z>0.0) {
        // Lens model: curved entrance, planar exit, finite receiver distance.
        let bottom=inside.xy*(height/inside.z);
        let receiver=exit.transmitted.xy*(receiver_gap/exit.transmitted.z);
        // Single-pass approximation: secondary reflection energy goes to the
        // environment, with entrance reflected direction; no internal ray tree.
        let reflectance=1.0-(1.0-front.r)*(1.0-exit.r);
        return BevelTransport(bottom+receiver,front.reflected,reflectance,height/inside.z);
    }
    return BevelTransport(vec2<f32>(0.0),front.reflected,1.0,0.0);
}

fn bevel_normal(distance_px:f32,gradient:vec2<f32>,shape:vec3<f32>)->vec3<f32> {
    let t=clamp(-distance_px/shape.x,0.0,1.0);
    let slope=2.0*shape.y/shape.x*(1.0-t);
    return normalize(vec3<f32>(gradient*slope,-1.0));
}
fn beer_lambert(absorption:vec3<f32>,path_length:f32)->vec3<f32> {
    return exp(-absorption*clamp(path_length,0.0,128.0));
}
