//! The clock the router and the placer keep their time limits by. On the machine it is
//! `std::time::Instant`; in a web page (WebAssembly, the sandbox of pcbcraft.hardcraft.ai) the
//! standard library has no clock, and the page lends its own: `pcbcraft_now_ms`, milliseconds.

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;

#[cfg(target_arch = "wasm32")]
mod web {
    use std::time::Duration;

    #[link(wasm_import_module = "env")]
    extern "C" {
        fn pcbcraft_now_ms() -> f64;
    }

    #[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
    pub struct Instant(f64);

    impl Instant {
        pub fn now() -> Instant {
            // SAFETY: a function of the page that takes nothing and returns a number.
            Instant(unsafe { pcbcraft_now_ms() })
        }
        pub fn elapsed(&self) -> Duration {
            Instant::now().duration_since(*self)
        }
        pub fn duration_since(&self, earlier: Instant) -> Duration {
            Duration::from_secs_f64(((self.0 - earlier.0) / 1000.0).max(0.0))
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use web::Instant;
