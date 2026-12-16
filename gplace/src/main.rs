// SPDX-License-Identifier: Apache-2.0
//! pcbcraft-gpu: places a board's parts on the GPU for `pcbcraft place --gpu`. A program of its own
//! beside pcbcraft, as pcbcraft-store is, so that the engine needs no GPU library.
//!
//!   pcbcraft-gpu place    one line of JSON in (pcbcraft::gplace::job::ask), lines of JSON out
//!   pcbcraft-gpu info     the GPU it would use and what it gives

use pcbcraft::json::Json;
use pcbcraft_gplace::gpu::Gpu;
use std::io::{BufRead, Write};

fn out(j: Json) -> bool {
    let mut o = std::io::stdout().lock();
    writeln!(o, "{}", j.write()).and_then(|_| o.flush()).is_ok()
}

fn place() -> Result<(), String> {
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).map_err(|e| e.to_string())?;
    pcbcraft_gplace::answer(Json::parse(&line)?, &mut out)
}

fn main() {
    let r = match std::env::args().nth(1).as_deref() {
        Some("place") => place(),
        Some("info") => Gpu::new().map(|g| {
            println!("{}: buffers of {} MB, {} kB for a workgroup", g.name, g.limits.binding >> 20, g.limits.workgroup >> 10);
        }),
        _ => Err("pcbcraft-gpu place | info: run by pcbcraft place --gpu".into()),
    };
    if let Err(e) = r {
        out(Json::obj(vec![("error", e.as_str().into())]));
        std::process::exit(1);
    }
}
