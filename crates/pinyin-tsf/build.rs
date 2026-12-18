fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if os != "windows" {
        return;
    }
    println!("cargo:rerun-if-changed=rustpinyin.rc");
    println!("cargo:rerun-if-changed=../../assets/rustpinyin.ico");
    // The icon shown in the Windows language bar and Settings.
    let _ = embed_resource::compile("rustpinyin.rc", embed_resource::NONE);
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if arch == "x86" && env == "gnu" {
        // Export DllGetClassObject etc. undecorated, as COM expects.
        println!("cargo:rustc-cdylib-link-arg=-Wl,--enable-stdcall-fixup");
    }
}
