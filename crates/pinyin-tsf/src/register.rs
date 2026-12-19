//! COM and TSF registration (run by `regsvr32` from the installer, as admin).

use crate::{CLSID_TEXT_SERVICE, DISPLAY_NAME, GUID_PROFILE, GUID_PROFILE_TW, LANGID_ZH_CN, LANGID_ZH_TW};

const PROFILES: [(u16, u128); 2] = [(LANGID_ZH_TW, GUID_PROFILE_TW), (LANGID_ZH_CN, GUID_PROFILE)];
use windows::core::{w, Result, GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CLASSES_ROOT, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::*;

/// The TSF categories the service belongs to. IMMERSIVESUPPORT lets it run in
/// Store apps; SYSTRAYSUPPORT in the taskbar/Start search; UIELEMENTENABLED and
/// COMLESS are expected of modern text services.
const CATEGORIES: &[GUID] = &[
    GUID_TFCAT_TIP_KEYBOARD,
    GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
    GUID_TFCAT_TIPCAP_SECUREMODE,
    GUID_TFCAT_TIPCAP_COMLESS,
    GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
];

fn dll_path() -> Vec<u16> {
    let mut buf = vec![0u16; 1024];
    // SAFETY: buffer is valid; module() is this DLL's handle.
    let n = unsafe { GetModuleFileNameW(Some(crate::dll::module().into()), &mut buf) } as usize;
    buf.truncate(n);
    buf
}

fn clsid_key() -> String {
    format!("CLSID\\{{{:?}}}", GUID::from_u128(CLSID_TEXT_SERVICE))
}

fn set_string(key: HKEY, name: PCWSTR, value: &[u16]) -> Result<()> {
    let mut data: Vec<u16> = value.to_vec();
    data.push(0);
    // SAFETY: data is a NUL-terminated UTF-16 buffer.
    let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2) };
    unsafe { RegSetValueExW(key, name, None, REG_SZ, Some(bytes)) }.ok()
}

fn create_key(path: &str) -> Result<HKEY> {
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(HKEY_CLASSES_ROOT, &HSTRING::from(path), None, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None)
    }
    .ok()?;
    Ok(key)
}

struct ComInit(bool);
impl ComInit {
    fn new() -> Self {
        // S_FALSE / RPC_E_CHANGED_MODE are fine: COM is already usable.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        ComInit(hr.is_ok())
    }
}
impl Drop for ComInit {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub fn register() -> Result<()> {
    let _com = ComInit::new();
    let path = dll_path();
    let name: Vec<u16> = DISPLAY_NAME.encode_utf16().collect();

    // COM server registration.
    let key = create_key(&clsid_key())?;
    set_string(key, PCWSTR::null(), &name)?;
    unsafe { let _ = RegCloseKey(key); }
    let key = create_key(&format!("{}\\InprocServer32", clsid_key()))?;
    set_string(key, PCWSTR::null(), &path)?;
    let apartment: Vec<u16> = "Apartment".encode_utf16().collect();
    set_string(key, w!("ThreadingModel"), &apartment)?;
    unsafe { let _ = RegCloseKey(key); }

    let clsid = GUID::from_u128(CLSID_TEXT_SERVICE);
    unsafe {
        let mgr: ITfInputProcessorProfileMgr = CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
        for (lang, profile) in PROFILES {
            mgr.RegisterProfile(&clsid, lang, &GUID::from_u128(profile), &name, &path, 0, HKL::default(), 0, true, 0)?;
        }
        let cats: ITfCategoryMgr = CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)?;
        for c in CATEGORIES {
            cats.RegisterCategory(&clsid, c, &clsid)?;
        }
    }
    Ok(())
}

pub fn unregister() -> Result<()> {
    let _com = ComInit::new();
    let clsid = GUID::from_u128(CLSID_TEXT_SERVICE);
    unsafe {
        if let Ok(cats) = CoCreateInstance::<_, ITfCategoryMgr>(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER) {
            for c in CATEGORIES {
                let _ = cats.UnregisterCategory(&clsid, c, &clsid);
            }
        }
        if let Ok(mgr) = CoCreateInstance::<_, ITfInputProcessorProfileMgr>(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER) {
            for (lang, profile) in PROFILES {
                let _ = mgr.UnregisterProfile(&clsid, lang, &GUID::from_u128(profile), 0);
            }
        }
        let r = RegDeleteTreeW(HKEY_CLASSES_ROOT, &HSTRING::from(clsid_key()));
        if r != ERROR_SUCCESS && r != ERROR_FILE_NOT_FOUND {
            return r.ok();
        }
    }
    Ok(())
}
