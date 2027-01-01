//! Вшивает в exe иконку, манифест и сведения о версии.

fn main() {
    let version = env!("CARGO_PKG_VERSION");
    println!("cargo::rerun-if-changed=assets");
    let macros = [format!("VERSION={},0", version.replace('.', ",")), format!("VERSION_TEXT=\"{version}\"")];
    embed_resource::compile("assets/app.rc", &macros).manifest_required().expect("не удалось собрать ресурсы exe");
}
