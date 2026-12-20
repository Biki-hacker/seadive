fn main() {
    #[cfg(windows)]
    {
        let icon_path = std::path::Path::new("../../assets/seadive.ico");
        println!("cargo:rerun-if-changed={}", icon_path.display());
        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon_path.to_string_lossy().as_ref());
        res.set("ProductName", "Seadive");
        res.set(
            "FileDescription",
            "Seadive Native Windows Computer-Use CLI & TUI",
        );
        if let Err(err) = res.compile() {
            println!("cargo:warning=failed embedding Windows version resource: {err}");
        }
    }
}
