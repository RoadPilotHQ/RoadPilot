//! Optional diagnostics. Nothing here takes part in control decisions or talks to the game.

pub mod journal;
mod narrator;
pub use narrator::input_lines;
pub mod recorder;
pub mod session;
