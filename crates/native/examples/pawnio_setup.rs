//! Runs the same module download the Settings button uses.
fn main() {
    println!("driver installed: {}", framekit_native::pawnio::driver_installed());
    println!("download: {:?}", framekit_native::pawnio::download_modules());
    println!("modules present: {}", framekit_native::pawnio::modules_present());
}
