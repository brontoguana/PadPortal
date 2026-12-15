fn main() {
    println!("cargo:rerun-if-changed=assets/padportal.ico");
    println!("cargo:rerun-if-changed=assets/padportal.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        if std::path::Path::new("assets/padportal.ico").exists() {
            res.set_icon("assets/padportal.ico");
        }
        res.set_manifest_file("assets/padportal.manifest");
        res.set("ProductName", "PadPortal");
        res.set("FileDescription", "PadPortal - PlayStation controllers for Minecraft Bedrock");
        res.set("CompanyName", "PadPortal contributors");
        res.set("LegalCopyright", "MIT License");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed Windows resources: {e}");
        }
    }
}
