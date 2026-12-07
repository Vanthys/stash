// The app's icon, so the launcher looks like Stash in Explorer, shortcuts
// and the taskbar entry pinned to it.
fn main() {
    println!("cargo:rerun-if-changed=launcher.rc");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        embed_resource::compile("launcher.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
