use windows::Win32::Graphics::Dxgi::*;
fn main() {
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            let d = a.GetDesc1().unwrap();
            println!("adapter {i}: {}", String::from_utf16_lossy(&d.Description).trim_end_matches('\0'));
            let mut o = 0;
            while let Ok(out) = a.EnumOutputs(o) {
                let od = out.GetDesc().unwrap();
                println!("   output {o}: {:?}", od.DesktopCoordinates);
                o += 1;
            }
            i += 1;
        }
    }
}
