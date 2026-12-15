// SPDX-License-Identifier: Apache-2.0
//! The spot a person changed by hand is found from the restore points, spots like it are found
//! by their pictures, and copper is put right piece by piece only where nothing breaks.

#![cfg(unix)]

use pcbcraft::alike;
use pcbcraft::copper::{self, Edit};
use pcbcraft::geom::Pt;
use pcbcraft::habits::{self, Scope};
use pcbcraft::json::Json;
use pcbcraft::project::Project;
use pcbcraft::route::{self, RouteParams};
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::{changes, kicad};

#[test]
fn spots_like_the_one_put_right_are_found() {
    let home = std::env::temp_dir().join(format!("pcbcraft-alike-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::env::set_var("PCBCRAFT_HOME", &home);
    for (k, v) in [("GIT_AUTHOR_NAME", "test"), ("GIT_AUTHOR_EMAIL", "test@example.org"), ("GIT_COMMITTER_NAME", "test"), ("GIT_COMMITTER_EMAIL", "test@example.org")] {
        std::env::set_var(k, v);
    }
    let dir = home.join("lamp");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("lamp.kicad_pcb");
    let (mut b, doc) = kicad::parse(&synth::board(&SynthParams { parts: 14, seed: 7, layers: 2, placed: true, ..Default::default() })).unwrap();
    route::route(&mut b, &RouteParams { max_iter: 12, optimize_passes: 0, ..RouteParams::default() }, &mut |_, _| true);
    std::fs::write(dir.join("lamp.kicad_pro"), "{}\n").unwrap();
    kicad::save(&b, &doc, &file, &kicad::SaveOptions::default()).unwrap();
    Project::of(&file).save_point("route", "", Json::Null, Json::obj(vec![])).unwrap();

    // By hand: a track that ends on a pad gets a bend in the middle, half a millimetre aside.
    let (mut b, doc) = kicad::load(&file).unwrap();
    let pads = b.abs_pads();
    let i = b.tracks.iter().position(|t| t.a.dist(t.b) > 2.0 && pads.iter().any(|p| p.net == t.net && (p.shape.sdf(t.a) <= 0.0 || p.shape.sdf(t.b) <= 0.0))).expect("a track ending on a pad");
    let t = b.tracks[i].clone();
    let d = t.b - t.a;
    let mid = t.a + d * 0.5 + Pt::new(-d.y, d.x) * (0.5 / d.len());
    b.tracks[i].b = mid;
    b.tracks.push(pcbcraft::board::Track { a: mid, b: t.b, ..t.clone() });
    kicad::save(&b, &doc, &file, &kicad::SaveOptions::default()).unwrap();
    let c = changes::since_last_point(&file).unwrap().expect("the change is seen");
    habits::add(&file, "bend", Scope::Board, "a bend", c.to_json()).unwrap();
    let pt = changes::take(&file, &c, false, "").unwrap();

    // The example is found from the habit's own record, and by the point it names.
    let h = habits::for_board(&file).into_iter().find(|h| h.name == "bend").unwrap();
    let ex = habits::example_of(&file, &h).unwrap();
    assert_eq!(ex.points.1, pt.id);
    assert!(!ex.spots.is_empty(), "the changed copper makes a spot");
    assert!(alike::change_seen(&ex, 0) > 0.0, "the pictures see the change");
    assert_eq!(alike::example(&file, pt.id, &[]).unwrap().points, ex.points);

    // The board as it is now has the change: its own spot is no longer one to put right, while
    // on the board before it is found, its picture the same as the example's.
    let (now, _) = kicad::load(&file).unwrap();
    let same = |f: &alike::Found| f.spot.at.dist(ex.spots[0].at) < 0.05 && f.spot.net == now.net_id(ex.before.net_name(ex.spots[0].net)).unwrap();
    assert!(!alike::find(&now, &ex, 0.5, 50).iter().any(same), "the spot put right is not found again");
    let before = alike::find(&ex.before, &ex, 0.5, 50);
    assert!(before.iter().any(|f| same(f) && f.context > 0.99 && f.before > 0.99), "{:?}", before.iter().map(|f| (f.spot.at, f.context)).collect::<Vec<_>>());

    // Copper by hand: a track split in two where it runs is no change to the connections; taking
    // it up loses one, and is refused.
    let j = now.tracks.iter().position(|t| t.a.dist(t.b) > 1.0).unwrap();
    let t = now.tracks[j].clone();
    let split = Edit { drop_tracks: vec![j], tracks: vec![(t.layer, t.width, t.net, vec![t.a, (t.a + t.b) * 0.5, t.b])], ..Edit::default() };
    let after = split.apply(&now).unwrap();
    assert_eq!(after.tracks.len(), now.tracks.len() + 1);
    copper::judge(&now, &after).unwrap();
    let gone = Edit { drop_tracks: vec![j], ..Edit::default() }.apply(&now).unwrap();
    assert!(copper::judge(&now, &gone).unwrap_err().contains("connection is lost"));
    assert!(Edit { drop_vias: vec![now.vias.len()], ..Edit::default() }.apply(&now).is_err(), "a via that is not there");
    // Listed by a name that holds through writes, and that name finds the track again.
    let id = copper::track_id(&now, &t);
    assert!(copper::list(&now, t.a, 0.5).iter().any(|l| l.starts_with(&format!("{id} "))));
    assert_eq!(copper::resolve(&now, &id).unwrap(), ('t', vec![j]));
    assert_eq!(copper::resolve(&after, &id).unwrap_err().contains("no track"), true, "split, the track is another");

    // Drawn by hand in the app: the example is between two restore points, a spot answered no is
    // kept as a lesson and not offered again for that example, one answered yes is kept too.
    let first = Project::of(&file).points().first().unwrap().id;
    let ex2 = alike::example_between(&file, first, pt.id).unwrap();
    assert_eq!(ex2.spots.len(), ex.spots.len());
    let offered = alike::find(&ex.before, &ex2, 0.5, 50);
    let f = offered.first().expect("something is offered on the board before");
    alike::record(&file, &ex2, f, false, "not one of those").unwrap();
    alike::record(&file, &ex2, offered.last().unwrap(), true, "").unwrap();
    let no = alike::refused(&file, first, pt.id);
    assert_eq!(no.len(), 1);
    assert!(no[0].1.dist(f.spot.at) < 0.01 && no[0].0 == ex2.before.net_name(f.spot.net));
    assert!(alike::refused(&file, first, pt.id + 1).is_empty(), "another example has its own answers");
    let lessons = std::fs::read_to_string(Project::of(&file).dir.join(alike::LESSONS)).unwrap();
    assert_eq!(lessons.lines().count(), 2);
    assert!(lessons.contains("\"said\":\"not one of those\""));

    // Taking copper up by hand may leave a link open, as long as no fault comes; laying it again
    // closes it.
    assert!(copper::judge_with(&now, &gone, true).is_ok());
    assert!(copper::open_links(&gone) > copper::open_links(&now));

    // A picture to look at is a PNG of the size asked for.
    let png = alike::png(&now, t.a, 1.0, t.layer, t.net, 50.0);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 100);
    let _ = std::fs::remove_dir_all(&home);
}
