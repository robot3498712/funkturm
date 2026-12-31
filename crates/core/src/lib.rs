pub mod analysis;
pub mod audio;
pub mod broadcast;
pub mod deck;
pub mod decode;
pub mod effects;
pub mod engine;
pub mod limiter;
pub mod mic;
pub mod monitor;
mod ogg_opus;
pub mod preset;
pub mod queue;
pub mod record;
pub mod server;
pub mod show;
pub mod source;
pub mod tags;

/// Everything inside runs at this rate, in stereo.
pub const RATE: usize = 44_100;
pub type Frame = [f32; 2];
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Decoders meet all kinds of damaged files. If one panics, that is only this file's problem.
fn contain<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("the file is damaged".into()))
}

#[test]
fn a_panic_becomes_an_error() {
    assert!(contain::<()>(|| panic!("on purpose")).is_err());
    assert_eq!(contain(|| Ok(1)).unwrap(), 1);
}

pub fn db(value: f32) -> f32 {
    10f32.powf(value / 20.)
}
