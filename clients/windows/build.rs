fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    println!("cargo:rerun-if-changed=freefall.rc");
    println!("cargo:rerun-if-changed=freefall.manifest");
    embed_resource::compile_for("freefall.rc", ["freefall-app"], embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
