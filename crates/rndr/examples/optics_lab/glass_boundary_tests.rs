//! Direct f32 GPU hit classification, using the production WGSL function verbatim.
use super::*;
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    struct Wake(std::thread::Thread);
    impl std::task::Wake for Wake {
        fn wake(self: std::sync::Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(std::sync::Arc::new(Wake(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(value) => return value,
            std::task::Poll::Pending => std::thread::park(),
        }
    }
}
#[test]
#[ignore = "requires native GPU"]
fn gpu_contact_grazing_boundary_parity() {
    use wgpu::util::DeviceExt;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).unwrap();
    eprintln!("boundary adapter: {:?}", adapter.get_info());
    let (device, queue) = block_on(adapter.request_device(&Default::default())).unwrap();
    let mut cases = vec![];
    for gap in [-20.0, -0.02, 0.0, 0.0005, 0.02, 20.0] {
        let mut s = Solid {
            second: true,
            ..Solid::default()
        };
        s.centers[1] = P(696.0 + gap, 355.0, 0.0);
        for y in [355.0, 448.98, 449.0, 449.02] {
            let mut o = P(200.0, y, 0.0);
            let d = P(1.0, 0.0, 0.0);
            for _ in 0..5 {
                cases.push((s, o, d));
                if let Some(h) = s.hit(o, d) {
                    o = h.p;
                } else {
                    break;
                }
            }
        }
    }
    for x in [342.0, 342.02, 459.0, 577.98, 578.0, 578.02] {
        cases.push((Solid::default(), P(x, 355.0, -300.0), P(0.0, 0.0, 1.0)));
    }
    let mut input = vec![];
    for (s, o, d) in &cases {
        for p in [
            *o,
            *d,
            s.centers[0],
            s.centers[1],
            s.radii,
            P(if s.second { 1.0 } else { 0.0 }, 0.0, 0.0),
        ] {
            input.extend([p.0 as f32, p.1 as f32, p.2 as f32, 0.0]);
        }
    }
    let production = include_str!("glass.wgsl");
    let hit = &production
        [production.find("struct Hit").unwrap()..production.find("fn irradiance").unwrap()];
    let source = format!(
        r#"
struct Scene {{c0:vec4<f32>,c1:vec4<f32>,radii:vec4<f32>,settings:vec4<f32>}}
var<private> u:Scene;
struct Ray {{o:vec4<f32>,d:vec4<f32>,c0:vec4<f32>,c1:vec4<f32>,radii:vec4<f32>,settings:vec4<f32>}}
@group(0) @binding(0) var<storage,read> rays:array<Ray>;
@group(0) @binding(1) var<storage,read_write> results:array<vec4<f32>>;
{hit}
@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id:vec3<u32>) {{
 let r=rays[id.x];u=Scene(r.c0,r.c1,r.radii,vec4<f32>(0.0,0.0,r.settings.x,0.0));
 let h=hit(r.o.xyz,r.d.xyz);results[2u*id.x]=vec4<f32>(h.p,h.t);results[2u*id.x+1u]=vec4<f32>(h.n,0.0);
}}
"#
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &shader,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let input_bytes: Vec<u8> = input.iter().flat_map(|v| v.to_le_bytes()).collect();
    let data = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &input_bytes,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let size = (cases.len() * 32) as u64;
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: data.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(cases.len() as u32, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, size);
    queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    read.slice(..)
        .map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().unwrap();
    let bytes = read.slice(..).get_mapped_range().unwrap();
    let values: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|v| f32::from_le_bytes(v.try_into().unwrap()))
        .collect();
    for (i, (s, o, d)) in cases.iter().enumerate() {
        let v = &values[i * 8..i * 8 + 8];
        let cpu = s.hit(*o, *d);
        assert_eq!(
            cpu.is_some(),
            v[3] < 1e19,
            "case {i}: {o:?} {s:?} GPU={v:?}"
        );
        if let Some(h) = cpu {
            let p = P(v[0] as f64, v[1] as f64, v[2] as f64);
            let n = P(v[4] as f64, v[5] as f64, v[6] as f64);
            assert!(
                (p - h.p).dot(p - h.p).sqrt() < 0.02,
                "position case {i}: {v:?} {h:?}"
            );
            assert!((n - h.n).dot(n - h.n).sqrt() < 0.002, "normal case {i}");
        }
    }
    eprintln!(
        "boundary CPU/WGSL: {} hit/miss/position/normal probes passed",
        cases.len()
    );
}
