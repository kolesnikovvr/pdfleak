//! `std::time::Instant` panics on `wasm32-unknown-unknown`, so there the host tells the time.
#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;

#[cfg(target_arch = "wasm32")]
pub use host::Instant;

#[cfg(target_arch = "wasm32")]
mod host {
    use std::ops::Add;
    use std::time::Duration;

    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        /// Milliseconds from any fixed point.
        safe fn now() -> f64;
    }

    /// Milliseconds on the host's clock.
    #[derive(Clone, Copy, PartialEq, PartialOrd)]
    pub struct Instant(f64);

    impl Instant {
        pub fn now() -> Self {
            Instant(now())
        }
    }

    impl Add<Duration> for Instant {
        type Output = Instant;
        fn add(self, more: Duration) -> Instant {
            Instant(self.0 + more.as_secs_f64() * 1000.0)
        }
    }
}
