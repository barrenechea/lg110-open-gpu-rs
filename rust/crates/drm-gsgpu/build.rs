fn main() {
    println!("cargo::rustc-link-arg-cdylib=-Wl,-soname,libdrm_gsgpu.so.1");
    println!("cargo::rerun-if-changed=build.rs");
}
