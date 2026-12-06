//! The report lines the commands print.

use pcbcraft::board::Board;
use pcbcraft::classes::Near;
use pcbcraft::drc::Violation;
use pcbcraft::geom::Pt;
use pcbcraft::report;

#[test]
fn a_fault_of_distance_tells_how_near_and_how_near_it_may_be() {
    let v = Violation { kind: "clearance", nets: (1, 2), at: Pt::new(1.0, 2.5), actual: 0.1234, required: 0.2, what: "track A to pad B".into() };
    assert_eq!(report::violation_line(&v), "  clearance  track A to pad B at (1.00, 2.50): 0.123 mm, needs 0.200");
}

#[test]
fn a_fault_without_a_distance_has_no_figures() {
    let v = Violation { kind: "dangling", nets: (1, 1), at: Pt::new(3.0, 4.0), actual: 0.0, required: 0.0, what: "track end of A".into() };
    assert_eq!(report::violation_line(&v), "  dangling   track end of A at (3.00, 4.00)");
}

#[test]
fn a_skew_line_tells_the_spread_and_each_length() {
    let lines = report::skew_lines(&[(vec!["D+".into(), "D-".into()], 0.5, vec![10.0, 11.25])]);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("1.25 mm apart, 0.5 allowed: D+ 10.00, D- 11.25 mm"), "{}", lines[0]);
}

#[test]
fn near_pairs_past_four_are_summed_on_one_line() {
    let b = Board { nets: (0..12).map(|i| format!("N{i}")).collect(), layers: vec!["F.Cu".into()], ..Default::default() };
    let near: Vec<Near> = (0..6).map(|i| Near { a: 2 * i, b: 2 * i + 1, layer: 0, by: 0.5, length: 2.0, least: -0.1 }).collect();
    let lines = report::near_lines(&b, &near);
    assert_eq!(lines.len(), 5);
    assert!(lines[0].starts_with("  near       N0 and N1 on F.Cu: 2.0 mm of track nearer than 0.5 mm, 0.00 mm at the nearest"), "{}", lines[0]);
    assert!(lines[4].contains("… and 2 more pairs of nets, 12.0 mm of track in all"), "{}", lines[4]);
}
