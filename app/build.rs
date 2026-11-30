fn main() {
    println!("cargo:rerun-if-changed=framekit.rc");
    println!("cargo:rerun-if-changed=assets/brand/framekit.ico");
    embed_resource::compile("framekit.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("compile framekit.rc");
}
