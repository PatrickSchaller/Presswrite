//! Embeds a Windows application manifest. Without one, Windows draws buttons,
//! message boxes and menus in the old Windows 95 style: the manifest asks for
//! version 6 of the common controls, which follow the current Windows theme.
//! It also declares per-monitor DPI awareness and UTF-8 as the code page.
//! Also embeds the app icon and delay-loads vulkan-1.dll (see below).

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest::embed_manifest(embed_manifest::new_manifest("Presswrite"))
            .expect("couldn't embed the Windows manifest");
    }
    // The app icon, for the exe, the Start menu and the pickers' title bars.
    // Needs a resource compiler (rc.exe, from Visual Studio's C++ tools), so
    // it's skipped when cross-checking from another OS.
    if cfg!(windows) && std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_resource::compile("assets/presswrite.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("couldn't embed the app icon");
    }
    println!("cargo:rerun-if-changed=assets/presswrite.rc");
    println!("cargo:rerun-if-changed=assets/presswrite.ico");
    // whisper.cpp's GPU build links vulkan-1.dll, which graphics drivers
    // install. Loading it only when Whisper first uses it lets Presswrite start
    // on PCs without one (virtual machines, basic display drivers) and use
    // Parakeet there. `engine` checks for it before loading a Whisper model.
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if msvc && std::env::var_os("CARGO_FEATURE_VULKAN").is_some() {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:vulkan-1.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
