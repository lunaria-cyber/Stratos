fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/stratos.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/icon.ico")
            .set("ProductName", "Stratos")
            .set("FileDescription", "Stratos")
            .set("CompanyName", "lunaria-cyber")
            .set("LegalCopyright", "lunaria-cyber")
            .set("InternalName", "Stratos")
            .set("OriginalFilename", "Stratos.exe")
            .set_manifest_file("assets/stratos.manifest");
        if cfg!(not(windows)) {
            resource.set_windres_path("x86_64-w64-mingw32-windres").set_ar_path("x86_64-w64-mingw32-ar");
        }
        resource.compile().expect("could not embed the icon");
    }
}
