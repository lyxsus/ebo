// Set the distribution dylib's identity before Apple ld computes its UUID.
// Keep ordinary Cargo builds and other targets on their default link settings.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=EBO_NATIVE_DISTRIBUTION");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && std::env::var("EBO_NATIVE_DISTRIBUTION").as_deref() == Ok("1")
    {
        println!("cargo::rustc-link-arg-cdylib=-Wl,-install_name,@rpath/libebo_ffi.dylib");
    }
}
