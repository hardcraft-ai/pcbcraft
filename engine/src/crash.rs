// SPDX-License-Identifier: Apache-2.0
//! When pcbcraft itself fails: a report written to a file that says where in the code and with
//! what command, and nothing of the board. A board may be someone's secret: its file names, part
//! values, net names and notes stay out, so the report can be sent as it is.

use std::path::PathBuf;

/// Where the reports are kept.
pub fn dir() -> PathBuf {
    crate::models::cache_dir().parent().map(|p| p.join("crashes")).unwrap_or_else(|| PathBuf::from("crashes"))
}

/// The command line with everything that could tell of the board taken out: files become their
/// kind, words that are not numbers, options or references (U3, R12.1) become `…`.
pub fn plain_command(argv: &[String]) -> String {
    // A reference of a part or a pad (U3, R12.1) tells nothing of the board's secrets.
    let reference = |a: &str| {
        let r = a.split('.').next().unwrap_or("");
        let l = r.chars().take_while(|c| c.is_ascii_uppercase()).count();
        l > 0 && l <= 4 && r.len() > l && r[l..].chars().all(|c| c.is_ascii_digit())
    };
    let option = |a: &str| a.starts_with('-') && a.chars().nth(1).is_some_and(|c| c.is_ascii_alphabetic() || c == '-');
    let number = |a: &str| a.split([',', ':', 'x']).all(|p| p.is_empty() || p.parse::<f64>().is_ok());
    let mut out = Vec::new();
    for (i, a) in argv.iter().enumerate() {
        let file = a.contains(".kicad_") || a.ends_with(".json") || a.ends_with(".csv") || a.ends_with(".svg") || a.ends_with(".png") || (a.contains('/') || a.contains('\\')) && std::path::Path::new(a).exists();
        let w = if file && i > 0 && !option(a) {
            match a.rsplit_once('.') {
                Some((_, ext)) if ext.len() <= 10 && !ext.contains('/') => format!("FILE.{ext}"),
                _ => "PATH".into(),
            }
        } else if i == 0 || option(a) || number(a) || reference(a) {
            a.clone()
        } else {
            "…".into()
        };
        out.push(w);
    }
    out.join(" ")
}

/// Write a report when the program panics, and tell where it is.
pub fn install() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    std::panic::set_hook(Box::new(move |info| {
        // A worker thread's panic that is caught and answered (explore, the name placer) is not
        // a crash of the program, but it is a fault all the same: reported too.
        let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "(no message)".into());
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let trace = std::backtrace::Backtrace::force_capture();
        let version = format!("{} ({})", env!("CARGO_PKG_VERSION"), crate::service::commit().map(|c| format!("commit {}{}", &c[..c.len().min(7)], if crate::service::build().ends_with("-dirty") { ", with changes beside it" } else { "" })).unwrap_or_else(|| "a local build".into()));
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let text = format!(
            "pcbcraft crash report\n\nversion   {version}\nsystem    {} {}\ncommand   pcbcraft {}\nthread    {thread}\nat        {at}\nmessage   {msg}\n\nThe message may name a part or a net of the board: read it before sending.\n\nbacktrace\n{trace}\n",
            std::env::consts::OS,
            std::env::consts::ARCH,
            plain_command(&argv),
        );
        let d = dir();
        let name = format!("crash-{}-{}.txt", crate::project::now_iso().replace([':', '-'], "").chars().take(15).collect::<String>(), std::process::id());
        let file = d.join(name);
        let wrote = std::fs::create_dir_all(&d).and_then(|_| std::fs::write(&file, &text)).is_ok();
        eprintln!("\npcbcraft hit a fault of its own, not of the board: {msg}\n  at {at}, version {version}; where the command goes on, that step was left out");
        if wrote {
            eprintln!("  a report is in {}: the command without the board's names, the place in the code, the version", file.display());
        }
        eprintln!("  to report it: https://github.com/hardcraft-ai/pcbcraft/issues (the skill bug-report says how, without the board)");
    }));
}

#[cfg(test)]
mod tests {
    use super::plain_command;

    #[test]
    fn the_board_stays_out() {
        let argv: Vec<String> = ["route", "/work/secret/Pump_ctrl.kicad_pcb", "--link", "/MOTOR_EN", "--layers", "h,v", "U3.12", "--at", "12.5,30", "-o", "C:\\x\\y.kicad_pcb", "--add", "pump runs hot"].iter().map(|s| s.to_string()).collect();
        assert_eq!(plain_command(&argv), "route FILE.kicad_pcb --link … --layers … U3.12 --at 12.5,30 -o FILE.kicad_pcb --add …");
    }
}
