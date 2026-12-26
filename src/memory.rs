//! Leave headroom for the editor and OS, including when the page file is disabled.
use anyhow::Result;

#[cfg(any(windows, test))]
fn guard(physical: u64, commit: u64) -> Result<()> {
    const MIB: u64 = 1024 * 1024;
    anyhow::ensure!(
        physical >= 256 * MIB && commit >= 384 * MIB,
        "Недостаточно памяти. Закройте другие программы и повторите."
    );
    Ok(())
}

pub(super) fn check() -> Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut info = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: this is a writable, correctly sized MEMORYSTATUSEX for the call.
        if unsafe { GlobalMemoryStatusEx(&mut info) } != 0 {
            guard(info.ullAvailPhys, info.ullAvailPageFile)?;
        }
    }
    Ok(())
}

#[test]
fn memory_headroom() {
    let mib = 1 << 20;
    assert!(guard(1500 * mib, 2000 * mib).is_ok());
    assert!(guard(128 * mib, 2000 * mib).is_err());
    assert!(guard(1500 * mib, 250 * mib).is_err());
}
