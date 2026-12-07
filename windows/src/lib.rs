//! Presswrite for Windows: hold a shortcut, talk, release, and the words are
//! pasted where your cursor is. Everything runs on this PC.
//!
//! The modules here have no Windows dependencies, so their tests run on any
//! OS. The Windows app itself is in `src/win`.

pub mod cleanup;
pub mod config;
pub mod engine;
pub mod format;
pub mod gesture;
pub mod natural;
pub mod resample;
pub mod segmenter;
pub mod shortcut;
pub mod spelling;
pub mod text;
pub mod vocabulary;
