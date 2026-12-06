//! A footprint against the public facts read from the part's datasheet.

use pcbcraft::datasheet::{check, numbers_of, Verdict};
use sourcecraft::json::Json;

fn facts() -> Vec<Json> {
    vec![Json::parse(r#"{"mpn":"USBLC6-4SC6","maker":"STMicroelectronics","package":{"name":"SOT-23-6","pins":6},"marking":"UL46","footprints":["Package_TO_SOT_SMD:SOT-23-6"],"read":[{"doc":"https://example.com/usblc6.pdf"}]}"#).unwrap()]
}
fn nums(n: &str) -> Vec<String> {
    vec![n.to_string()]
}

#[test]
fn a_footprint_the_facts_name_fits() {
    let c = check("Package_TO_SOT_SMD:SOT-23-6", &nums("usblc6-4sc6"), Some(6), &facts()).unwrap();
    assert_eq!(c.verdict, Verdict::Listed);
    assert_eq!(c.marking, "UL46");
    assert_eq!(c.doc, "https://example.com/usblc6.pdf");
}

#[test]
fn another_package_is_a_conflict() {
    let c = check("Package_TO_SOT_SMD:SOT-363_SC-70-6", &nums("USBLC6-4SC6"), Some(6), &facts()).unwrap();
    assert!(c.conflict(), "{c:?}");
    assert!(c.say().starts_with("CONFLICT: the footprint is SOT-363"), "{}", c.say());
}

#[test]
fn too_few_pads_for_the_pins_is_a_conflict() {
    let c = check("Package_TO_SOT_SMD:SOT-23-6", &nums("USBLC6-4SC6"), Some(5), &facts()).unwrap();
    assert_eq!(c.verdict, Verdict::Conflict("the footprint has 5 pads, the datasheet's SOT-23-6 6 pins".into()));
}

#[test]
fn the_same_package_in_another_footprint_is_said() {
    let c = check("MyLib:SOT-23-6_handsolder", &nums("USBLC6-4SC6"), None, &facts()).unwrap();
    assert_eq!(c.verdict, Verdict::SamePackage, "{c:?}");
}

#[test]
fn a_part_found_by_its_sellers_code_or_its_value() {
    let cat = vec![Json::parse(r#"{"id":"P0001","mpn":"USBLC6-4SC6","sources":[{"seller":"jlcpcb","code":"C7519"}]}"#).unwrap()];
    assert_eq!(numbers_of("C7519", "ESD", &cat), vec!["C7519", "USBLC6-4SC6", "ESD"]);
    assert!(check("Package_TO_SOT_SMD:SOT-23-6", &numbers_of("C7519", "ESD", &cat), None, &facts()).is_some());
    assert!(check("Package_TO_SOT_SMD:SOT-23-6", &numbers_of("", "USBLC6-4SC6", &[]), None, &facts()).is_some());
    assert!(check("Package_TO_SOT_SMD:SOT-23-6", &numbers_of("", "100n", &[]), None, &facts()).is_none());
}

#[test]
fn a_symbol_stands_for_the_numbers_it_names() {
    use pcbcraft::datasheet::symbol_fits;
    assert!(symbol_fits("MCU_ST_STM32F0:STM32F072C8Tx", "STM32F072C8T6"));
    assert!(symbol_fits("Power_Protection:USBLC6-4SC6", "usblc6-4sc6"));
    assert!(symbol_fits("Transistor_FET:BSS123", "BSS123-7-F"));
    assert!(!symbol_fits("Transistor_FET:BSS123", "BSS1234"));
    assert!(!symbol_fits("MCU_ST_STM32F0:STM32F072C8Tx", "STM32F072CBT6"));
}

#[test]
fn a_symbol_of_a_preferred_part_is_marked() {
    let cat = vec![Json::parse(r#"{"id":"P0002","mpn":"USBLC6-4SC6","package":"SOT-23-6","lifecycle":"Active","preferred":true,"sources":[{"seller":"digikey","stock":9},{"seller":"jlcpcb","stock":9}]}"#).unwrap()];
    assert_eq!(pcbcraft::datasheet::preferred_for("Power_Protection:USBLC6-4SC6", &cat, &facts()), Some(("P0002".into(), "USBLC6-4SC6".into(), true)));
    assert_eq!(pcbcraft::datasheet::preferred_for("Power_Protection:USBLC6-2SC6", &cat, &facts()), None);
}
