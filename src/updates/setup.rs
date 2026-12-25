//! Installing a release from a Windows copy that can't replace itself.
//!
//! A `spotifast.exe` with neither marker beside it (built from source, or
//! copied out of its folder) is refused by fastframe-update, since nothing
//! says what may be replaced. The signed Windows Installer package never
//! touches that copy: it installs Spotifast for this user, in the user's own
//! Programs folder, without administrator rights. So when the person asks,
//! the app downloads the package, checks it like any update, installs it and
//! starts the installed copy once this one has quit. That copy has the
//! installer marker and updates itself from then on.

use anyhow::{Context, Result, ensure};
use ring::digest::{Context as Digest, SHA256};
use ring::signature::{ED25519, UnparsedPublicKey};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// More than any release's `checksums.txt`.
const MANIFEST_LIMIT: u64 = 1024 * 1024;
/// More than any release's package.
const PACKAGE_LIMIT: u64 = 512 * 1024 * 1024;

/// The installed copy to start once this process has given up its place as
/// the running one.
static NEXT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The Windows Installer package of `version` for processor `arch`.
pub fn package_name(version: &str, arch: &str) -> Option<String> {
    (super::plain_version(version) && matches!(arch, "x86_64" | "aarch64"))
        .then(|| format!("spotifast-v{version}-{arch}-pc-windows-msvc.msi"))
}

/// Whether the package would leave the running copy alone. One that runs
/// from the folder the package installs to would be closed and replaced
/// halfway through.
pub fn leaves_this_copy_alone() -> bool {
    let Some(running) = std::env::current_exe()
        .ok()
        .and_then(|path| path.canonicalize().ok())
    else {
        return false;
    };
    let default = std::env::var_os("LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join("Programs").join("Spotifast"));
    apart(&running, installed_folder().into_iter().chain(default))
}

fn apart(running: &Path, folders: impl IntoIterator<Item = PathBuf>) -> bool {
    !folders.into_iter().any(|folder| {
        folder
            .canonicalize()
            .is_ok_and(|folder| running.parent() == Some(folder.as_path()))
    })
}

/// Downloads `version`'s package, installs it, and remembers the installed
/// copy for [`start_next`]. `installing` is called once the package has been
/// checked, right before it runs.
pub fn install(
    proxy: &crate::settings::ProxyConfig,
    version: &str,
    progress: impl FnMut(u64, u64),
    installing: impl FnOnce(),
) -> Result<()> {
    let name = package_name(version, std::env::consts::ARCH)
        .context("This release has no installer for this computer")?;
    let client = crate::http::blocking_builder(proxy)
        .map_err(anyhow::Error::msg)?
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(15 * 60))
        .build()?;
    let folder = Folder::create()?;
    let package = folder.0.join(&name);
    download(
        |file| {
            let response = client
                .get(format!("{}/v{version}/{file}", super::DOWNLOADS))
                .send()?
                .error_for_status()?;
            Ok((response.content_length(), Box::new(response) as _))
        },
        include_str!("../../assets/update-public-key.hex"),
        &name,
        &package,
        progress,
    )?;
    installing();
    run_package(&package)?;
    let executable = installed_folder()
        .map(|folder| folder.join("spotifast.exe"))
        .filter(|path| path.is_file())
        .context("The new version was installed, but could not be found")?;
    *NEXT.lock().unwrap_or_else(|lock| lock.into_inner()) = Some(executable);
    Ok(())
}

/// Starts the copy [`install`] installed, if it did. Called when the app has
/// closed: a copy started earlier would only bring up the old one's window.
pub fn start_next() {
    let next = NEXT.lock().unwrap_or_else(|lock| lock.into_inner()).take();
    if let Some(executable) = next
        && let Err(error) = std::process::Command::new(&executable).spawn()
    {
        log::error!("could not start {}: {error}", executable.display());
    }
}

type Body = (Option<u64>, Box<dyn Read>);

/// Writes the release file `name` to `path`, only trusting what the
/// `checksums.txt` signed with `key` says about it. `get` answers with a
/// release file's size, when known, and contents.
fn download(
    get: impl Fn(&str) -> Result<Body>,
    key: &str,
    name: &str,
    path: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<()> {
    let small = |file: &str| -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        get(file)?
            .1
            .take(MANIFEST_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MANIFEST_LIMIT, "{file} is too large");
        Ok(bytes)
    };
    let manifest = small("checksums.txt")?;
    let signature = small("checksums.txt.sig")?;
    UnparsedPublicKey::new(&ED25519, decode_hex(key)?)
        .verify(&manifest, &signature)
        .map_err(|_| anyhow::anyhow!("The update publisher signature could not be verified"))?;
    let expected = checksum(std::str::from_utf8(&manifest)?, name)?;

    let (size, body) = get(name)?;
    let mut body = body.take(PACKAGE_LIMIT + 1);
    let mut file = std::fs::File::create_new(path)?;
    let mut digest = Digest::new(&SHA256);
    let mut buffer = vec![0; 256 * 1024];
    let mut received = 0;
    loop {
        let count = body.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        received += count as u64;
        ensure!(
            received <= PACKAGE_LIMIT,
            "The update download is too large"
        );
        digest.update(&buffer[..count]);
        file.write_all(&buffer[..count])?;
        progress(received, size.unwrap_or(0));
    }
    file.sync_all()?;
    ensure!(
        digest.finish().as_ref() == expected,
        "The download couldn't be verified. Try downloading it again."
    );
    Ok(())
}

/// The SHA-256 a verified `checksums.txt` lists for exactly `name`.
fn checksum(manifest: &str, name: &str) -> Result<Vec<u8>> {
    let mut listed = manifest.lines().filter_map(|line| {
        let (digest, file) = line.split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name).then_some(digest)
    });
    let digest = listed
        .next()
        .context("The release is missing the update checksum")?;
    ensure!(listed.next().is_none(), "Duplicate checksum for the update");
    decode_hex(digest)
}

/// 32 bytes from their 64 hexadecimal digits.
fn decode_hex(text: &str) -> Result<Vec<u8>> {
    let text = text.trim();
    ensure!(
        text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "Invalid update checksum or key"
    );
    (0..text.len())
        .step_by(2)
        .map(|at| Ok(u8::from_str_radix(&text[at..at + 2], 16)?))
        .collect()
}

/// A new folder of this download's own, removed with everything in it.
struct Folder(PathBuf);

impl Folder {
    fn create() -> Result<Self> {
        let path =
            std::env::temp_dir().join(format!("spotifast-setup-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            log::warn!("could not remove {}: {error}", self.0.display());
        }
    }
}

/// Installs `package` silently, for this user.
#[cfg(windows)]
fn run_package(package: &Path) -> Result<()> {
    let system = std::env::var_os("SystemRoot").context("Windows has no system folder")?;
    let status =
        std::process::Command::new(PathBuf::from(system).join("System32").join("msiexec.exe"))
            .arg("/i")
            .arg(package)
            .args(["/qn", "/norestart"])
            .status()?;
    match status.code() {
        // The others ask for a restart, for files that were in use.
        Some(0 | 1641 | 3010) => Ok(()),
        code => anyhow::bail!(
            "Windows Installer could not install the update (error {})",
            code.unwrap_or(-1)
        ),
    }
}

#[cfg(not(windows))]
fn run_package(_: &Path) -> Result<()> {
    anyhow::bail!("Only Windows installs this package")
}

/// Where the package installed Spotifast for this user (spotifast.wxs
/// writes it), if it did.
#[cfg(windows)]
fn installed_folder() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let mut text = vec![0_u16; 32 * 1024];
    let mut bytes = u32::try_from(size_of_val(text.as_slice())).ok()?;
    // SAFETY: the buffer holds `bytes` bytes, and both names end in NUL.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows_sys::w!("Software\\Spotifast\\Installer"),
            windows_sys::w!("InstallFolder"),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if read != 0 {
        return None;
    }
    let length = text.iter().position(|unit| *unit == 0)?;
    (length > 0).then(|| std::ffi::OsString::from_wide(&text[..length]).into())
}

#[cfg(not(windows))]
fn installed_folder() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    const NAME: &str = "spotifast-v1.2.3-x86_64-pc-windows-msvc.msi";
    const PACKAGE: &[u8] = b"a Windows Installer package";

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn listing(package: &[u8], name: &str) -> String {
        let digest = ring::digest::digest(&SHA256, package);
        format!("{}  {name}\n", hex(digest.as_ref()))
    }

    /// Downloads from a release with this `checksums.txt`, signed with a
    /// test key, and this package. Returns what was written.
    fn fetch(manifest: &str, signed: &str, package: &'static [u8]) -> Result<Vec<u8>> {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap();
        let signature = pair.sign(signed.as_bytes()).as_ref().to_vec();
        let folder = Folder::create()?;
        let path = folder.0.join(NAME);
        let mut last = (0, 0);
        download(
            |file| {
                let bytes = match file {
                    "checksums.txt" => manifest.as_bytes().to_vec(),
                    "checksums.txt.sig" => signature.clone(),
                    NAME => package.to_vec(),
                    _ => anyhow::bail!("no such file: {file}"),
                };
                Ok((
                    Some(bytes.len() as u64),
                    Box::new(std::io::Cursor::new(bytes)) as _,
                ))
            },
            &hex(pair.public_key().as_ref()),
            NAME,
            &path,
            |received, total| last = (received, total),
        )?;
        assert_eq!(last, (package.len() as u64, package.len() as u64));
        Ok(std::fs::read(&path)?)
    }

    #[test]
    fn a_signed_package_is_downloaded_whole() {
        let manifest = listing(b"other", "other.zip") + &listing(PACKAGE, NAME);
        assert_eq!(fetch(&manifest, &manifest, PACKAGE).unwrap(), PACKAGE);
    }

    #[test]
    fn a_changed_release_is_refused() {
        let manifest = listing(PACKAGE, NAME);
        let refused = |manifest: &str, signed: &str, package| {
            fetch(manifest, signed, package).unwrap_err().to_string()
        };
        // Someone replaced checksums.txt, or the package.
        assert!(refused(&manifest, "another list", PACKAGE).contains("signature"));
        assert!(refused(&manifest, &manifest, b"something else").contains("verified"));
        // The signed list doesn't have this version's package, or has two.
        let older = listing(PACKAGE, &NAME.replace("1.2.3", "1.2.2"));
        assert!(refused(&older, &older, PACKAGE).contains("missing"));
        let twice = manifest.repeat(2);
        assert!(refused(&twice, &twice, PACKAGE).contains("Duplicate"));
    }

    #[test]
    fn only_plain_versions_and_released_processors_have_a_package() {
        assert_eq!(package_name("1.2.3", "x86_64").as_deref(), Some(NAME));
        assert_eq!(package_name("1.2.3/../x", "x86_64"), None);
        assert_eq!(package_name("1.2.3", "x86"), None);
    }

    #[test]
    fn a_copy_in_the_installation_folder_is_not_apart() {
        let folder = Folder::create().unwrap();
        let folder = folder.0.canonicalize().unwrap();
        let installed = folder.join("installed");
        std::fs::create_dir(&installed).unwrap();
        let folders = || [folder.join("missing"), installed.clone()];
        assert!(!apart(&installed.join("spotifast.exe"), folders()));
        assert!(apart(&folder.join("spotifast.exe"), folders()));
    }
}
