fn main() {
    slint_build::compile("ui/app.slint").expect("the interface compiles");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/saganak.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("the Windows resources compile");
    }
}
