// Puts the presence5 icon into the Windows programs (presence5.rc points at
// assets/presence5.ico). Does nothing for other systems.
fn main() {
    println!("cargo:rerun-if-changed=presence5.rc");
    println!("cargo:rerun-if-changed=../assets/presence5.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("presence5.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
}
