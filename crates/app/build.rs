fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // The icon and version Explorer shows.
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .compile()
        .expect("the Windows SDK's resource compiler is needed");
}
