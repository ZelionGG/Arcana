#[path = "build/changelog.rs"]
mod changelog;

fn main() {
    let mut library = std::collections::HashMap::from([(
        "lucide".to_string(),
        std::path::PathBuf::from(lucide_slint::lib()),
    )]);
    library.insert("changelog".into(), changelog::generate());
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_bundled_translations(std::path::PathBuf::from("lang"))
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_library_paths(library);
    slint_build::compile_with_config("ui/app.slint", config).unwrap();
}
