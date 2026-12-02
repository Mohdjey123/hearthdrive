//! Whether this is the copy of HearthDrive from the Microsoft Store, which
//! Windows runs as a package (MSIX).
//!
//! Three things differ there. Files made under `%LOCALAPPDATA%` would land
//! in a private copy of it, so the data goes to the package's own folder,
//! which is not redirected. Start-up entries belong in the package's
//! manifest, not the registry. And the Store replaces the app, so it never
//! installs updates itself.

use std::path::{Path, PathBuf};

/// The package this program is part of: its family name, as used in
/// `%LOCALAPPDATA%\Packages`. `None` for an ordinary install.
///
/// A program started by some other packaged app inherits that app's
/// identity, so the program must also be inside the package's folder.
pub fn family_name() -> Option<&'static str> {
    static FAMILY: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    FAMILY
        .get_or_init(|| {
            let (family, folder) = current_package()?;
            is_inside(&std::env::current_exe().ok()?, &folder).then_some(family)
        })
        .as_deref()
}

/// Whether this copy came as a package from the Microsoft Store.
pub fn is_store_app() -> bool {
    family_name().is_some()
}

/// Where a packaged copy keeps its data. Windows removes it with the app.
pub fn data_dir(local_app_data: &Path, family: &str) -> PathBuf {
    local_app_data.join("Packages").join(family).join("LocalState").join("HearthDrive")
}

/// Whether `file` is somewhere below `folder`, in any letter case.
fn is_inside(file: &Path, folder: &Path) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    !folder.as_os_str().is_empty() && lower(file).starts_with(lower(folder))
}

#[cfg(windows)]
fn current_package() -> Option<(String, PathBuf)> {
    use windows_sys::Win32::Storage::Packaging::Appx::{GetCurrentPackageFamilyName, GetCurrentPackagePath};
    // SAFETY: both write at most `len` UTF-16 units, ending in a zero, and
    // set `len` to what they wrote (with the zero).
    let read = |call: unsafe extern "system" fn(*mut u32, *mut u16) -> u32| -> Option<String> {
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        if unsafe { call(&mut len, buf.as_mut_ptr()) } != 0 {
            return None;
        }
        let end = (len as usize).saturating_sub(1).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    };
    Some((read(GetCurrentPackageFamilyName)?, PathBuf::from(read(GetCurrentPackagePath)?)))
}

#[cfg(not(windows))]
fn current_package() -> Option<(String, PathBuf)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_outside_a_package_is_not_the_store_app() {
        // Also when another packaged app started it (its identity is
        // inherited, its folder is not).
        assert_eq!(family_name(), None);
    }

    #[test]
    #[cfg(windows)]
    fn only_programs_in_the_packages_folder_belong_to_it() {
        let package = Path::new(r"C:\Program Files\WindowsApps\Me.HearthDrive_1.1.24.0_x64__abc");
        assert!(is_inside(Path::new(r"c:\program files\windowsapps\me.hearthdrive_1.1.24.0_x64__abc\nexus-service.exe"), package));
        assert!(!is_inside(Path::new(r"C:\Program Files\WindowsApps\Me.HearthDrive_1.1.24.0_x64__abcd\x.exe"), package));
        assert!(!is_inside(Path::new(r"C:\Users\me\HearthDrive\nexus-service.exe"), package));
        assert!(!is_inside(Path::new(r"C:\x.exe"), Path::new("")));
    }

    #[test]
    fn data_goes_to_the_packages_own_folder() {
        let dir = data_dir(Path::new("local"), "Me.HearthDrive_abc");
        assert!(dir.ends_with("Packages/Me.HearthDrive_abc/LocalState/HearthDrive"));
    }
}
