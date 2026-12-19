// O Meson passa PKGDATADIR e APP_ID no ambiente (ver rust/meson.build);
// recompilar quando mudarem, porque main.rs os lê com option_env!().
fn main() {
    println!("cargo:rerun-if-env-changed=PKGDATADIR");
    println!("cargo:rerun-if-env-changed=APP_ID");
}
