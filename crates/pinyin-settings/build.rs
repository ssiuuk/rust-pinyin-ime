fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() != "windows" {
        return;
    }
    println!("cargo:rerun-if-changed=settings.rc");
    println!("cargo:rerun-if-changed=settings.manifest");
    let _ = embed_resource::compile("settings.rc", embed_resource::NONE);
}
