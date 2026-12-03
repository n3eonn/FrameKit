//! Runs the same downloads the Settings buttons use (the driver installer is only
//! downloaded and checksum-verified here, not started).
fn main() {
    println!("driver installed: {}", framekit_native::pawnio::driver_installed());
    println!("driver installer: {:?}", framekit_native::pawnio::download_driver_installer());
    println!("download: {:?}", framekit_native::pawnio::download_modules());
    println!("modules present: {}", framekit_native::pawnio::modules_present());
}
