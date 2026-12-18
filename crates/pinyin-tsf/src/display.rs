//! Display attributes: tells apps to draw a dotted underline under composing text.

use crate::GUID_DISPLAY_ATTRIBUTE_INPUT;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::core::{implement, Result, BSTR, GUID};
use windows::Win32::Foundation::{E_INVALIDARG, S_FALSE};
use windows::Win32::UI::TextServices::*;

fn attribute() -> TF_DISPLAYATTRIBUTE {
    TF_DISPLAYATTRIBUTE {
        crText: TF_DA_COLOR { r#type: TF_CT_NONE, ..Default::default() },
        crBk: TF_DA_COLOR { r#type: TF_CT_NONE, ..Default::default() },
        lsStyle: TF_LS_DOT,
        fBoldLine: false.into(),
        crLine: TF_DA_COLOR { r#type: TF_CT_NONE, ..Default::default() },
        bAttr: TF_ATTR_INPUT,
    }
}

#[implement(ITfDisplayAttributeInfo)]
pub struct InputAttribute;

impl ITfDisplayAttributeInfo_Impl for InputAttribute_Impl {
    fn GetGUID(&self) -> Result<GUID> {
        Ok(GUID::from_u128(GUID_DISPLAY_ATTRIBUTE_INPUT))
    }
    fn GetDescription(&self) -> Result<BSTR> {
        Ok(BSTR::from("Rust Pinyin composition"))
    }
    fn GetAttributeInfo(&self, pda: *mut TF_DISPLAYATTRIBUTE) -> Result<()> {
        if pda.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: checked non-null; TSF passes a writable struct.
        unsafe { *pda = attribute() };
        Ok(())
    }
    fn SetAttributeInfo(&self, _pda: *const TF_DISPLAYATTRIBUTE) -> Result<()> {
        Ok(())
    }
    fn Reset(&self) -> Result<()> {
        Ok(())
    }
}

#[implement(IEnumTfDisplayAttributeInfo)]
pub struct AttributeEnum {
    pos: AtomicU32,
}

impl AttributeEnum {
    pub fn create() -> IEnumTfDisplayAttributeInfo {
        AttributeEnum { pos: AtomicU32::new(0) }.into()
    }
}

impl IEnumTfDisplayAttributeInfo_Impl for AttributeEnum_Impl {
    fn Clone(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        Ok(AttributeEnum { pos: AtomicU32::new(self.pos.load(Ordering::Relaxed)) }.into())
    }
    fn Next(&self, count: u32, info: *mut Option<ITfDisplayAttributeInfo>, fetched: *mut u32) -> Result<()> {
        let mut n = 0;
        if count > 0 && !info.is_null() && self.pos.load(Ordering::Relaxed) == 0 {
            // SAFETY: TSF provides room for `count` entries.
            unsafe { info.write(Some(InputAttribute.into())) };
            self.pos.store(1, Ordering::Relaxed);
            n = 1;
        }
        if !fetched.is_null() {
            unsafe { *fetched = n };
        }
        if n == count {
            Ok(())
        } else {
            Err(S_FALSE.into())
        }
    }
    fn Reset(&self) -> Result<()> {
        self.pos.store(0, Ordering::Relaxed);
        Ok(())
    }
    fn Skip(&self, count: u32) -> Result<()> {
        if count > 0 {
            self.pos.store(1, Ordering::Relaxed);
        }
        Ok(())
    }
}
