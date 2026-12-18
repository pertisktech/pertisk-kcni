use std::fs;
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use pertisk_common::Config;
use tracing::info;

pub fn install(cfg: &Config) -> Result<()> {
    if cfg.cni_exclusive {
        check_exclusive(&cfg.cni_conf_dst)?;
    }
    copy_if_changed(&cfg.cni_bin_src, &cfg.cni_bin_dst)?;
    set_executable(&cfg.cni_bin_dst)?;
    if cfg.cni_conf_src.exists() {
        copy_if_changed(&cfg.cni_conf_src, &cfg.cni_conf_dst)?;
    } else if !cfg.cni_conf_dst.exists() {
        anyhow::bail!(
            "CNI conflist missing: {} and {}",
            cfg.cni_conf_src.display(),
            cfg.cni_conf_dst.display()
        );
    }
    info!(
        bin = %cfg.cni_bin_dst.display(),
        conf = %cfg.cni_conf_dst.display(),
        "CNI files installed"
    );
    Ok(())
}

fn check_exclusive(conf_dst: &Path) -> Result<()> {
    let dir = conf_dst
        .parent()
        .ok_or_else(|| anyhow!("CNI conf path has no parent"))?;
    if !dir.exists() {
        return Ok(());
    }
    let ours = conf_dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    for entry in fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ours {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".conflist") || lower.ends_with(".conf") || lower.ends_with(".json") {
            anyhow::bail!(
                "exclusive CNI check failed; found {name} in {}",
                dir.display()
            );
        }
    }
    Ok(())
}

fn copy_if_changed(src: &Path, dst: &Path) -> Result<()> {
    if !src.exists() {
        anyhow::bail!("missing source {}", src.display());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let src_bytes = fs::read(src).with_context(|| format!("read {}", src.display()))?;
    if dst.exists() {
        let dst_bytes = fs::read(dst).with_context(|| format!("read {}", dst.display()))?;
        if src_bytes == dst_bytes {
            return Ok(());
        }
    }
    let tmp = dst.with_extension("tmp");
    fs::write(&tmp, &src_bytes).with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, dst).with_context(|| format!("rename to {}", dst.display()))?;
    info!(path = %dst.display(), "updated CNI file");
    Ok(())
}

fn set_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms)?;
    }
    Ok(())
}
