//! Gives the program its icon and description on Windows.

fn main() {
    println!("cargo::rerun-if-changed=../../assets/kanade.ico");
    #[cfg(windows)]
    {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("../../assets/kanade.ico").set("ProductName", "Kanade").set("FileDescription", "Kanade");
        // Without the tool that does this, the program only lacks its icon.
        if let Err(e) = r.compile() { println!("cargo::warning=The program has no icon: {e}") }
    }
}
