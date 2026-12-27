fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows-msvc") {
        let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let def_path = format!("{manifest_dir}\\aura_mf.def");
        println!("cargo:rustc-cdylib-link-arg=/DEF:{def_path}");
        println!("cargo:rerun-if-changed=aura_mf.def");
    }
}
