//! Embeds the nyxar icon and version info into the Windows executable.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/nyxar.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let icon = std::path::Path::new("../../assets/nyxar.ico");
    if !icon.exists() {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon.to_str().unwrap());
    res.set("FileDescription", "nyxar - agentic coding CLI");
    res.set("ProductName", "nyxar");
    if let Err(e) = res.compile() {
        println!("cargo:warning=could not embed the icon: {e}");
    }
}
