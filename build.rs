fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());

    // Single compile unit: WidgetWindow is imported & re-exported from main_window.slint
    // so both components (and the shared Palette global) end up in one generated module.
    slint_build::compile_with_config("ui/main_window.slint", config)
        .expect("Failed to compile ui/main_window.slint");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_manifest_file("assets/netpulse.manifest");
        res.set_icon("assets/netpulse.ico");
        res.set("ProductName", "NetPulse");
        res.set(
            "FileDescription",
            "NetPulse — Monitor. Analyze. Understand.",
        );
        res.set("LegalCopyright", "MIT License");
        if let Err(err) = res.compile() {
            println!("cargo:warning=Could not embed Windows resource manifest: {err}");
        }
    }
}
