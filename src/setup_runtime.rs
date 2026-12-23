//! Installer-only RSMM runtime. Never download or execute setup tools during play.
use crate::Result;
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Component, Path},
};

// RavenswatchModManager v6.3.0, src/rsmm/engine/loader_update.py
const PUBLIC_KEY: &str = "RWRm6aBT+Z3/wpi/ys0CTprsRAFvzG+zsYddJUHzlqak/Krvwy4AmeTG";
const CHANNEL: &str =
    "https://github.com/Ravenswatch-Modding/RavenswatchModManager/releases/download/cli";
const MAX_ARCHIVE: u64 = 96 << 20;
const MAX_MANIFEST: u64 = 64 << 10;
const MANIFEST: &str = "cli.manifest.json";
const SIGNATURE: &str = "cli.manifest.json.minisig";

#[derive(Deserialize)]
struct Manifest {
    abi: u32,
    cli_version: u32,
    platforms: HashMap<String, Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    sha256: String,
}

fn signed_asset(raw: &[u8], signature: &[u8], platform: &str) -> Result<Asset> {
    let sig = Signature::decode(std::str::from_utf8(signature)?)?;
    PublicKey::from_base64(PUBLIC_KEY)?.verify(raw, &sig, false)?;
    let mut manifest: Manifest = serde_json::from_slice(raw)?;
    if manifest.abi != 1 || manifest.cli_version < 62 {
        return Err("Unsupported RSMM CLI version. Update Buddy or supply RSMM_CLI.".into());
    }
    let asset = manifest
        .platforms
        .remove(platform)
        .ok_or("Missing RSMM platform")?;
    if asset.name != format!("rsmm-cli-{platform}.tar.gz")
        || !(1..=MAX_ARCHIVE).contains(&asset.size)
    {
        return Err("Unexpected RSMM CLI asset".into());
    }
    Ok(asset)
}

fn verify(asset: &Asset, bytes: &[u8]) -> Result<()> {
    if bytes.len() as u64 != asset.size || format!("{:x}", Sha256::digest(bytes)) != asset.sha256 {
        return Err("RSMM CLI download failed its size or SHA-256 check".into());
    }
    Ok(())
}

fn unpack(bytes: &[u8], folder: &Path, binary: &str) -> Result<()> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes).take(384 << 20));
    fs::create_dir(folder)?;
    for item in archive.entries()? {
        let mut item = item?;
        let path = item.path()?;
        let kind = item.header().entry_type();
        if !(kind.is_dir() || kind.is_file())
            || !(path == Path::new(binary) || path.starts_with("_internal"))
            || !path.components().all(|c| matches!(c, Component::Normal(_)))
            || path.to_string_lossy().contains([':', '\\'])
            || !item.unpack_in(folder)?
        {
            return Err("Unexpected entry in the RSMM CLI archive".into());
        }
    }
    if !folder.join(binary).is_file() || !folder.join("_internal").is_dir() {
        return Err("Incomplete RSMM CLI archive".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(folder.join(binary), fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn download(name: &str, limit: u64) -> Result<Vec<u8>> {
    #[cfg(windows)]
    let mut curl = {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot").ok_or("Missing Windows system root")?;
        let mut command = std::process::Command::new(Path::new(&root).join("System32/curl.exe"));
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        command
    };
    #[cfg(not(windows))]
    let mut curl = std::process::Command::new("/usr/bin/curl");
    let result = curl
        .args([
            "--disable",
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            "120",
            "--max-filesize",
            &limit.to_string(),
            &format!("{CHANNEL}/{name}"),
        ])
        .output()?;
    if !result.status.success() || result.stdout.len() as u64 > limit {
        return Err(format!(
            "Could not download {name}. Check your connection or set RSMM_CLI. {}",
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    Ok(result.stdout)
}

fn cached(cache: &Path, platform: &str) -> Result<Vec<u8>> {
    let read = |name: &str, limit: u64| -> Result<Vec<u8>> {
        let mut bytes = vec![];
        fs::File::open(cache.join(name))?
            .take(limit + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err("Oversized RSMM cache file".into());
        }
        Ok(bytes)
    };
    let asset = signed_asset(
        &read(MANIFEST, MAX_MANIFEST)?,
        &read(SIGNATURE, MAX_MANIFEST)?,
        platform,
    )?;
    let bytes = read(&asset.name, asset.size)?;
    verify(&asset, &bytes)?;
    Ok(bytes)
}

fn runtime(
    cache: &Path,
    platform: &str,
    offline: bool,
    fetch: impl Fn(&str, u64) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    if let Ok(bytes) = cached(cache, platform) {
        return Ok(bytes);
    }
    if offline {
        return Err(
            "Verified RSMM CLI unavailable offline. Run setup again or set RSMM_CLI.".into(),
        );
    }
    let raw = fetch(MANIFEST, MAX_MANIFEST)?;
    let signature = fetch(SIGNATURE, MAX_MANIFEST)?;
    let asset = signed_asset(&raw, &signature, platform)?;
    let bytes = fetch(&asset.name, asset.size)?;
    verify(&asset, &bytes)?;
    fs::create_dir_all(cache)?;
    // Only verified bytes are cached. Never execute files from this directory.
    for (name, data) in [
        (MANIFEST, &raw),
        (SIGNATURE, &signature),
        (&asset.name, &bytes),
    ] {
        let pending = cache.join(format!("{name}.{}.tmp", std::process::id()));
        fs::File::create_new(&pending)
            .and_then(|mut file| std::io::Write::write_all(&mut file, data))?;
        fs::rename(pending, cache.join(name))?;
    }
    Ok(bytes)
}

pub fn prepare(folder: &Path, offline: bool) -> Result<()> {
    let (platform, binary) = if cfg!(windows) {
        ("windows-x86_64", "rsmm.exe")
    } else {
        ("linux-x86_64", "rsmm")
    };
    let cache = crate::paths::current()?.data.join("rsmm-cli");
    let bytes = runtime(&cache, platform, offline, download)?;
    unpack(&bytes, folder, binary)
}

#[cfg(test)]
mod tests {
    use super::*;
    const RAW: &[u8] = include_bytes!("../tests/runtime/cli.manifest.json");
    const SIG: &[u8] = include_bytes!("../tests/runtime/cli.manifest.json.minisig");

    #[test]
    fn verifies_upstream_and_rejects_tampering() {
        for platform in ["linux-x86_64", "windows-x86_64"] {
            let asset = signed_asset(RAW, SIG, platform).unwrap();
            assert!(verify(&asset, b"wrong bytes").is_err());
            assert!(signed_asset(&RAW[1..], SIG, platform).is_err());
            assert!(signed_asset(RAW, &SIG[15..80], platform).is_err());
        }
    }

    #[test]
    fn offline_and_invalid_downloads_never_install() {
        let cache = std::env::temp_dir().join(format!("buddy-absent-{}", std::process::id()));
        assert!(runtime(&cache, "linux-x86_64", true, |_, _| panic!()).is_err());
        assert!(
            runtime(&cache, "linux-x86_64", false, |name, _| Ok(match name {
                MANIFEST => RAW.to_vec(),
                SIGNATURE => SIG.to_vec(),
                _ => vec![],
            }))
            .is_err()
        );
        assert!(!cache.exists());
    }

    #[test]
    #[ignore = "manual integration with upstream channel and a temporary RW_BUDDY_HOME"]
    fn upstream() {
        let root = std::env::var_os("RW_BUDDY_HOME").unwrap();
        prepare(&Path::new(&root).join("online"), false).unwrap();
        prepare(&Path::new(&root).join("offline"), true).unwrap();
    }
}
