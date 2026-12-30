fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/studio.slint", config).expect("studio.slint compiles");

    println!("cargo:rerun-if-changed=onyx.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("onyx.ico").set("ProductName", "Onyx").set("FileDescription", "Onyx Studio");
    r.compile().expect("the Windows SDK compiles the icon");
}
