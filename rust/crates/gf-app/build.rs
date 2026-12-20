fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=../../../assets/app.ico");
    println!("cargo:rerun-if-changed=../../../src/GlassFolders.App/app.manifest");
    embed_resource::compile("app.rc", embed_resource::NONE)
        .manifest_required()
        .expect("embedding app.rc (app icon and manifest) failed");
}
