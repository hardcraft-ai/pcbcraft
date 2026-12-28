// Trial, not for the repository: the step that sets vias beside walled pads, with time to spare.
use pcbcraft::{kicad, learn, route::RouteParams};
use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (mut b, doc) = kicad::load(Path::new(&a[1])).unwrap();
    let sec: f64 = a[2].parse().unwrap();
    let t = std::time::Instant::now();
    let r = learn::beside_walled(&mut b, &RouteParams::default(), 1, sec, &|l| eprintln!("{l}"));
    if let Some((x, y, n)) = r { println!("{} {} {} {} {} {} {n} {:.0}", x.open, y.open, x.faults, y.faults, x.walled, y.walled, t.elapsed().as_secs_f64()); } else { println!("- {:.0}", t.elapsed().as_secs_f64()); }
    if let Some(o) = a.get(3) { let _ = kicad::save(&b, &doc, Path::new(o), &Default::default()); }
}
