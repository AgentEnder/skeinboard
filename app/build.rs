//! Gives the Windows program its icon and its name.

fn main() {
    println!("cargo:rerun-if-changed=icon/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("icon/icon.ico")
        .set("ProductName", "Skeinboard")
        .set("FileDescription", "Skeinboard")
        .compile()
        .expect("the icon is added to the program");
}
