//! The glow on the black bars of a source monitor: one borderless window over the whole
//! monitor that continues the picture into its bars. It is never captured (see
//! `CaptureExclusion::Required`), so detecting the bars does not see it.

mod life;
mod plan;
mod spec;
#[cfg(test)]
mod test_support;
mod window;

pub use plan::BarsGlows;
