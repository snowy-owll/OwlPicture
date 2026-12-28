//! Embeds the icon and the manifest (screen density, control styles, long
//! paths) into the executable.

fn main() {
    println!("cargo:rerun-if-changed=assets");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/owlpicture.rc", embed_resource::NONE)
            .manifest_required()
            .expect("cannot embed the resources");
        // Only looking for a new version needs it: it is not to be loaded at
        // every start.
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:winhttp.dll");
            println!("cargo:rustc-link-arg-bins=delayimp.lib");
        }
    }
}
