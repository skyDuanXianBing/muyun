fn main() {
    println!("cargo:rerun-if-changed=ui/js/app-name.js");
    println!("cargo:rerun-if-changed=packaging/Info.plist");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let image = "src/platform/macos/original_image.m";
    println!("cargo:rerun-if-changed={image}");
    let refresh = "src/platform/macos/display_refresh.m";
    println!("cargo:rerun-if-changed={refresh}");
    let drop_view = "src/platform/macos/folder_drop.m";
    println!("cargo:rerun-if-changed={drop_view}");
    let notify = "src/platform/macos/notify.m";
    println!("cargo:rerun-if-changed={notify}");
    let preview = "src/platform/macos/preview.m";
    println!("cargo:rerun-if-changed={preview}");
    cc::Build::new()
        .file(image)
        .file(preview)
        .file(notify)
        .file(drop_view)
        .file(refresh)
        .flag("-fobjc-arc")
        .flag("-fobjc-exceptions")
        .compile("muyun_display_refresh");
    let names = include_str!("ui/js/app-name.js");
    let display = names
        .lines()
        .find_map(|line| {
            line.strip_prefix("export const APP_NAME = '")?
                .strip_suffix("';")
        })
        .expect("application name");
    let identifier = include_str!("packaging/Info.plist")
        .split_once("<key>CFBundleIdentifier</key><string>")
        .and_then(|(_, v)| v.split_once("</string>"))
        .expect("bundle identifier")
        .0;
    let version = include_str!("packaging/Info.plist")
        .split_once("<key>CFBundleShortVersionString</key><string>")
        .and_then(|(_, v)| v.split_once("</string>"))
        .map(|(s, _)| s)
        .expect("application version");
    println!("cargo:rustc-env=MUYUN_VERSION={version}");
    println!("cargo:rustc-env=CFBundleDisplayName={display}");
    println!("cargo:rustc-env=CFBundleIdentifier={identifier}");
}
