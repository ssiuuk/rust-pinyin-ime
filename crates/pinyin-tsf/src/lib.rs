//! Windows Text Services Framework (TSF) text input processor for the Rust Pinyin IME.
//!
//! Google Pinyin shipped both a legacy IMM32 `.ime` and a TSF text service. Modern
//! Windows (8 through 11) routes all input, including Store/UWP apps, the Start
//! menu search and Windows Terminal, through TSF, so this crate is TSF only.
//!
//! The DLL is loaded into each app that receives keyboard input. It holds no
//! network code: updates and sync run in `pinyinctl.exe`, and dictionary files are
//! memory-mapped so all apps share one copy.
//!
//! On other platforms this crate compiles to nothing, so the workspace builds and
//! tests on Linux/macOS.

#[cfg(windows)]
mod candwin;
#[cfg(windows)]
mod display;
#[cfg(windows)]
mod dll;
#[cfg(windows)]
mod edit;
#[cfg(windows)]
mod keys;
#[cfg(windows)]
mod langbar;
#[cfg(windows)]
mod punctpad;
#[cfg(windows)]
mod register;
#[cfg(windows)]
mod service;
#[cfg(windows)]
mod sta;

#[cfg(windows)]
pub use dll::{DllCanUnloadNow, DllGetClassObject, DllRegisterServer, DllUnregisterServer};

/// COM class id of the text service.
pub const CLSID_TEXT_SERVICE: u128 = 0xa03817cf_c24d_4e79_8cdb_80cc5cd3a841;
/// The language profile under Chinese (Simplified, PRC).
pub const GUID_PROFILE: u128 = 0x76c76085_447b_4f2c_808e_5a07d17343db;
/// The language profile under Chinese (Traditional, Taiwan). Both profiles are
/// the same input method; the output script is a setting (Traditional by default).
pub const GUID_PROFILE_TW: u128 = 0x91dada08_8cd6_40a4_85b3_eb87be396d80;
/// Display attribute for text being composed (dotted underline).
pub const GUID_DISPLAY_ATTRIBUTE_INPUT: u128 = 0x7ab10f3d_27fa_4773_8fc1_31d6d033e6b5;
/// Simplified Chinese (PRC).
pub const LANGID_ZH_CN: u16 = 0x0804;
/// Traditional Chinese (Taiwan).
pub const LANGID_ZH_TW: u16 = 0x0404;
pub const DISPLAY_NAME: &str = "Rust Pinyin 拼音輸入法";
