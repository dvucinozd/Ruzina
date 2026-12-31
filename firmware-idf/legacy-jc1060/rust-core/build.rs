//! Compiles the deck screen for the software renderer, only with `slint-ui`.
fn main() {
    #[cfg(feature = "slint-ui")]
    {
        let ui = "ui/overview.slint";
        println!("cargo:rerun-if-changed={ui}");
        // Both weights are embedded as bitmaps. Without these the compiler embeds only the
        // family's first face, and every bold text is drawn with it.
        let fonts = ["ui/fonts/DejaVuSans.ttf", "ui/fonts/DejaVuSans-Bold.ttf"];
        for font in fonts {
            println!("cargo:rerun-if-changed={font}");
        }
        // SAFETY: a build script's only thread; the Slint compiler starts its own later.
        unsafe {
            std::env::set_var("SLINT_DEFAULT_FONT", fonts[0]);
            std::env::set_var("SLINT_FONT_PATH", fonts[1]);
        }
        let config = slint_build::CompilerConfiguration::new()
            .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer)
            .with_style("fluent".into());
        slint_build::compile_with_config(ui, config).expect("deck screen compiles");
    }
}
