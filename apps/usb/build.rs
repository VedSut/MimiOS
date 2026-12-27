fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    // программа с правами администратора лежит в «Загрузках»: DLL берём только из System32, а не из её папки
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    // права нужны только настоящей сборке: иначе cargo test и --shot не запустить без запроса UAC
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\app.manifest");
    }
}
