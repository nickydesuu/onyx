fn main() {
    println!("cargo:rerun-if-changed=onyx.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("onyx.ico").set("ProductName", "Onyx").set("FileDescription", "Onyx");
    r.compile().expect("the Windows SDK compiles the icon");
}
