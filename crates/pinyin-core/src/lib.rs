//! Platform-independent core of the Rust Pinyin IME: syllables, dictionaries,
//! sentence forming, learning, the typing session and online-update parsing.

pub mod drive_folder;
pub mod engine;
pub mod lexicon;
pub mod script;
pub mod session;
pub mod syllable;
pub mod update;
pub mod userdict;

pub use engine::{Candidate, CandidateKind, Conversion, Engine};
pub use script::Script;
pub use session::{Key, Modifiers, Session, Settings, SwitchKey};

use std::path::PathBuf;

/// Standard folders on Windows: `%ProgramFiles%\RustPinyin\data` for the system
/// dictionary and `%APPDATA%\RustPinyin` for user data. Elsewhere (development),
/// `$PINYIN_SYS_DIR` / `$PINYIN_USER_DIR` or `~/.local/share/rust-pinyin`.
pub fn default_dirs() -> (PathBuf, PathBuf) {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let user = env("PINYIN_USER_DIR").unwrap_or_else(|| {
        if cfg!(windows) {
            env("APPDATA").unwrap_or_else(|| PathBuf::from(".")).join("RustPinyin")
        } else {
            env("HOME").unwrap_or_else(|| PathBuf::from(".")).join(".local/share/rust-pinyin")
        }
    });
    let sys = env("PINYIN_SYS_DIR").unwrap_or_else(|| {
        if cfg!(windows) {
            env("ProgramW6432")
                .or_else(|| env("ProgramFiles"))
                .unwrap_or_else(|| PathBuf::from("C:\\Program Files"))
                .join("RustPinyin")
                .join("data")
        } else {
            user.clone()
        }
    });
    (sys, user)
}
