//! A TSF edit session that runs a closure with the edit cookie.

use windows::core::{implement, Result};
use windows::Win32::UI::TextServices::{ITfEditSession, ITfEditSession_Impl};

#[implement(ITfEditSession)]
pub struct EditSession {
    f: crate::sta::Sta<Box<dyn Fn(u32) -> Result<()>>>,
}

impl EditSession {
    pub fn create(f: impl Fn(u32) -> Result<()> + 'static) -> ITfEditSession {
        EditSession { f: crate::sta::Sta::new(Box::new(f)) }.into()
    }
}

impl ITfEditSession_Impl for EditSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        (self.f)(ec)
    }
}
