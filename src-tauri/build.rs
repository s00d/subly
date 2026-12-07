fn main() {
    // `store_iap`: builds that sell Subly Pro through a store (Play Billing / StoreKit).
    // Android and iOS always; macOS only for the Mac App Store build (`--features store-iap`).
    println!("cargo::rustc-check-cfg=cfg(store_iap)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let mas = std::env::var_os("CARGO_FEATURE_STORE_IAP").is_some();
    if os == "android" || os == "ios" || (os == "macos" && mas) {
        println!("cargo::rustc-cfg=store_iap");
    }
    tauri_build::build()
}
