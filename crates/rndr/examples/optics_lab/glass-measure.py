#!/usr/bin/env python3
"""No dependencies. Run from checkout root; compiles a tiny dev-profile probe.
Baseline is read from Git, never from a mutable cache. No Cargo/release build.
Outputs grids (fixed exposure 15000, 5-point tent cells), metrics, and source.
"""
import pathlib
import subprocess
import textwrap

ROOT = pathlib.Path.cwd()
OUT = ROOT / 'local-captures/glass-polish'
OUT.mkdir(parents=True, exist_ok=True)
BASE = '58b45a32175a0ceab125f2db0782e545f5116e0b'
PATH = 'crates/rndr/examples/optics_lab/glass_math.rs'
(OUT / 'baseline_math.rs').write_bytes(subprocess.check_output(['git', 'show', BASE + ':' + PATH]))
source = r'''
#![allow(dead_code)]
#[path="BASELINE"] mod old;
#[path="CURRENT"] mod new;
use new::{Solid,P};
fn norm(a:&[f32])->f64 {a.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt()}
fn diff(a:&[f32],b:&[f32])->Vec<f32> {a.iter().zip(b).map(|(a,b)|a-b).collect()}
fn old_s(s:Solid)->old::Solid {old::Solid{centers:s.centers.map(|p|old::P(p.0,p.1,p.2)),radii:old::P(s.radii.0,s.radii.1,s.radii.2),second:s.second}}
fn save(name:&str,grid:&[f32]) {std::fs::write(format!("OUTPUT/{name}.f32"),grid.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>()).unwrap();}
fn main() {
 println!("pose,method,rel_l2,relative_step,step_error,input,received,escaped,cutoff,balance,peak,ms");
 for pose in ["single","near","merged","deformed-lamp","matched"] {
  let mut s=Solid::default();let mut lamp=P(350.,260.,-320.);
  if pose=="near" || pose=="merged" || pose=="deformed-lamp" {s.second=true;s.centers[1]=P(if pose=="near" {696.02} else {620.},355.,0.);}
  if pose=="deformed-lamp" {s.radii=P(150.,118.*94./150.,52.);lamp=P(520.,230.,-320.);}
  let index=if pose=="matched" {1.} else {1.5};
  // Same physical kernel/exposure, 16x production ray count. Also retain a
  // second, 8x reference to quantify reference uncertainty rather than calling
  // an arbitrary high count ground truth.
  let reference=new::illuminate_samples(&s,lamp,index,6,832,4);
  let reference2=new::illuminate_samples(&s,lamp,index,6,416,8);
  // 0.25-point simultaneous body/lamp motion, MUCH smaller than a grid cell.
  let mut moved=s;moved.centers[0].0+=0.25;if moved.second {moved.centers[1].0+=0.25;}
  let ml=lamp+P(0.25,-0.125,0.);
  let moved_ref=new::illuminate_samples(&moved,ml,index,6,832,4);
  let moved_ref2=new::illuminate_samples(&moved,ml,index,6,416,8);
  let ref_step=diff(&moved_ref.grid,&reference.grid);
  let a=old_s(s);let b=old_s(moved);
  let start=std::time::Instant::now();let before=old::illuminate(&a,old::P(lamp.0,lamp.1,lamp.2),index,6,208);let old_ms=start.elapsed().as_secs_f64()*1000.;
  let before_move=old::illuminate(&b,old::P(ml.0,ml.1,ml.2),index,6,208);
  let start=std::time::Instant::now();let after=new::illuminate(&s,lamp,index,6,208);let new_ms=start.elapsed().as_secs_f64()*1000.;
  let after_move=new::illuminate(&moved,ml,index,6,208);
  let start=std::time::Instant::now();let drag=new::illuminate_samples(&s,lamp,index,6,new::DRAG_DIRECTIONS,new::DRAG_SOURCE_SAMPLES);let drag_ms=start.elapsed().as_secs_f64()*1000.;
  let drag_move=new::illuminate_samples(&moved,ml,index,6,new::DRAG_DIRECTIONS,new::DRAG_SOURCE_SAMPLES);
  // Acceptance is numerical, not a fit to a screenshot. Reference uncertainty
  // must itself be smaller than the production error in each named pose.
  let old_error=norm(&diff(&before.grid,&reference.grid));
  let new_error=norm(&diff(&after.grid,&reference.grid));
  assert!(new_error < old_error*0.65, "{pose}: settled accuracy regressed");
  assert!(norm(&diff(&reference2.grid,&reference.grid)) < new_error, "{pose}: reference unresolved");
  if index != 1.0 {
   let old_step=norm(&diff(&diff(&before_move.grid,&before.grid),&ref_step));
   let new_step=norm(&diff(&diff(&after_move.grid,&after.grid),&ref_step));
   assert!(new_step < old_step*0.65, "{pose}: subpixel response regressed");
  }
  for (name,grid,mgrid,input,recv,esc,cut,peak,ms) in [
   ("before",&before.grid,&before_move.grid,before.input,before.received,before.escaped,before.cutoff,before.peak(),old_ms),
   ("after",&after.grid,&after_move.grid,after.input,after.received,after.escaped,after.cutoff,after.peak(),new_ms),
   ("drag",&drag.grid,&drag_move.grid,drag.input,drag.received,drag.escaped,drag.cutoff,drag.peak(),drag_ms),
   ("reference-half",&reference2.grid,&moved_ref2.grid,reference2.input,reference2.received,reference2.escaped,reference2.cutoff,reference2.peak(),0.),
   ("reference",&reference.grid,&moved_ref.grid,reference.input,reference.received,reference.escaped,reference.cutoff,reference.peak(),0.)] {
    assert!((input-recv-esc-cut).abs()<1e-9, "{pose} {name}: lost energy");
    let step=diff(mgrid,grid);
    println!("{pose},{name},{:.6},{:.6},{:.6},{input:.9},{recv:.9},{esc:.9},{cut:.9},{:.3e},{peak:.6},{ms:.3}",norm(&diff(grid,&reference.grid))/norm(&reference.grid),norm(&step)/norm(grid),norm(&diff(&step,&ref_step))/norm(&reference.grid),input-recv-esc-cut);
    save(&format!("{pose}-{name}"),grid);
  }
 }
}
'''
source = source.replace('BASELINE', str(OUT / 'baseline_math.rs')).replace('CURRENT', str(ROOT / PATH)).replace('OUTPUT', str(OUT))
(OUT / 'measure.rs').write_text(textwrap.dedent(source))
subprocess.run(['rustc', '--edition=2021', '-C', 'debuginfo=0', str(OUT / 'measure.rs'), '-o', str(OUT / 'measure')], check=True)
with (OUT / 'metrics.csv').open('w') as log:
    subprocess.run([str(OUT / 'measure')], stdout=log, check=True)
print((OUT / 'metrics.csv').read_text())
