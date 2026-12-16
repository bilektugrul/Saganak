fn main() {
    let config = slint_build::CompilerConfiguration::new().with_bundled_translations("ui/translations");
    slint_build::compile_with_config("ui/app.slint", config).expect("the interface compiles");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/saganak.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("the Windows resources compile");
    }
}
