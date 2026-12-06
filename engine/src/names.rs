// SPDX-License-Identifier: Apache-2.0
//! What a name says. Of a net: a ground, a supply. Of a part's reference: its letters (R, C, U …),
//! and with them what kind of part it is. One place for these rules, so that the plane chooser,
//! the review of support parts, the test points and the room maker all read a name the same way.

use crate::board::Part;

/// The reference without a panel's board prefix: T-C165 is C165.
pub fn own_ref(r: &str) -> &str {
    r.rsplit_once('-').map(|(_, b)| b).unwrap_or(r)
}

/// The letters a reference begins with, in capitals: C165 and T-C165 are C, ic4 is IC.
pub fn prefix(r: &str) -> String {
    own_ref(r).chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_uppercase()
}

/// The last part of a net name, without sheet path and in capitals: `/Power/+3V3` is `+3V3`.
pub fn short(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).to_uppercase()
}

/// A ground by its name: GND, GND1, GND_ISO, AGND, VSS …, and the same on a board of a panel
/// (T-GND). GNDDET is a signal that happens to begin the same way.
pub fn ground(name: &str) -> bool {
    let s = short(name);
    let s = s.split_once('-').filter(|(a, _)| a.len() == 1).map(|(_, b)| b.to_string()).unwrap_or(s);
    let numbered = s.strip_prefix("GND").is_some_and(|rest| rest.is_empty() || rest.starts_with('_') || rest.chars().all(|c| c.is_ascii_digit()));
    matches!(s.as_str(), "GNDD" | "GNDA" | "AGND" | "DGND" | "PGND" | "VSS" | "VSSA" | "GROUND" | "0V" | "EARTH") || numbered
}

/// A supply by its name, for boards whose pads do not say which pins are supply pins: +3V3,
/// -12V, VDD_MCU, V_BAT, 5V …
pub fn supply(name: &str) -> bool {
    let s = short(name);
    let rail = (s.starts_with('+') || s.starts_with('-')) && s.chars().nth(1).is_some_and(|c| c.is_ascii_digit());
    let bare: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    rail || ["VCC", "VDD", "VBAT", "VBUS", "VIN", "VSYS", "VCAP", "3V3", "1V8", "5V0", "12V"].iter().any(|k| bare.contains(k)) || matches!(s.as_str(), "5V" | "3V" | "12V" | "24V")
}

/// A chip by its reference: U or IC, with three pins or more.
pub fn chip_ref(r: &str, pins: usize) -> bool {
    matches!(prefix(r).as_str(), "U" | "IC") && pins >= 3
}

/// A chip: U or IC with three pads or more, or a part of more than eight pads that is no
/// connector, switch or test point, whatever its letter (some houses name their chips Q…).
pub fn chip(p: &Part) -> bool {
    chip_named(&p.refdes, p.pads.len())
}

/// The same by a reference and a count of pins, for a symbol of the schematic: the schematic and
/// the board must tell the same parts for chips, or a capacitor's owner read from the drawing is
/// lost on a chip named Q….
pub fn chip_named(r: &str, pins: usize) -> bool {
    chip_ref(r, pins) || (pins > 8 && !matches!(prefix(r).as_str(), "J" | "P" | "CN" | "SW" | "TP" | "X" | "XS"))
}

/// A part small enough to be moved out of a chip's way: no chip, connector, switch or hole, and
/// its body 40 mm² at most.
pub fn small(p: &Part) -> bool {
    !matches!(prefix(&p.refdes).as_str(), "U" | "IC" | "J" | "P" | "CN" | "SW" | "H" | "MH") && !chip(p) && p.body.w() * p.body.h() <= 40.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_is_known_by_its_pins_whatever_its_letter() {
        assert!(chip_named("U3", 8));
        assert!(chip_named("Q7", 48), "a house that names its chips Q");
        assert!(!chip_named("Q1", 3), "a transistor");
        assert!(!chip_named("J2", 20), "a connector");
        assert!(!chip_named("TP4", 12));
    }

    #[test]
    fn a_reference_by_its_letters() {
        assert_eq!((prefix("C165"), prefix("T-C165"), prefix("ic4"), prefix("#PWR01"), prefix("TP12")), ("C".to_string(), "C".to_string(), "IC".to_string(), String::new(), "TP".to_string()));
        assert_eq!(own_ref("B-U3"), "U3");
        assert!(chip_ref("U3", 8) && chip_ref("T-IC7", 48) && !chip_ref("U3", 2) && !chip_ref("Q1", 3));
    }

    #[test]
    fn a_net_by_its_name() {
        for g in ["GND", "/Power/GND", "GND1", "GND_ISO", "AGND", "VSS", "0V", "T-GND", "/B-GND"] {
            assert!(ground(g), "{g}");
        }
        for s in ["GNDDET", "GNDX", "TOP-GND", "+3V3", "SIGNAL", ""] {
            assert!(!ground(s), "{s}");
        }
        for v in ["+3V3", "-12V", "/MCU/VDD_MCU", "V_BAT", "VBUS", "5V", "VCAP_1", "+1.8V_IC7"] {
            assert!(supply(v), "{v}");
        }
        for s in ["GND", "SDA", "+", "V", "RESET", "Net-(U1-Pad3)"] {
            assert!(!supply(s), "{s}");
        }
        assert_eq!(short("/Power/+3v3"), "+3V3");
    }
}
