fn main() {
    // Builds the Visual C++ runtime into nexus-service.exe, so it also starts
    // on computers that do not have it (Tauri does the same for the app).
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        static_vcruntime::metabuild();
    }
    println!("cargo:rerun-if-changed=build.rs");
}
