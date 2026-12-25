fn main() {
    // Otherwise the library carries the full path of the folder it was built in.
    println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/librusty.dylib");
    println!("cargo:rerun-if-changed=build.rs");
}
