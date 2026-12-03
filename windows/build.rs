//! Embeds a Windows application manifest. Without one, Windows draws buttons,
//! message boxes and menus in the old Windows 95 style: the manifest asks for
//! version 6 of the common controls, which follow the current Windows theme.
//! It also declares per-monitor DPI awareness and UTF-8 as the code page.

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest::embed_manifest(embed_manifest::new_manifest("Presswrite"))
            .expect("couldn't embed the Windows manifest");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
