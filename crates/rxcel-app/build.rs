//! Embed the app icon and version info into the Windows executable.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/rxcel.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/rxcel.ico");
        res.set("ProductName", "rxcel");
        res.set("FileDescription", "rxcel spreadsheet");
        if let Err(e) = res.compile() {
            // Missing resource compiler: build without an embedded icon rather than fail.
            println!("cargo:warning=icon not embedded: {e}");
        }
    }
}
