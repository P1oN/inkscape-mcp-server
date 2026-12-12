//! A receipt is derived from a verified Runtime and a specific launcher.
//! Repairing that proof never requires replacing either executable.
use super::*;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Review {
    before: Option<(FileIdentity, u32)>,
    after: FileIdentity,
}

fn baseline(path: &Path) -> Result<Option<(FileIdentity, u32)>> {
    ancestor(path)?;
    match optional(path)? {
        Some(id) => Ok(Some((id, file_mode(path)?))),
        None => Ok(None),
    }
}

pub(super) fn inspect(root: &Path, pair: &Pair) -> Result<Option<Review>> {
    let Some((path, bytes)) = pending_launcher_receipt(root, pair)? else {
        return Ok(None);
    };
    Ok(Some(Review {
        before: baseline(&path)?,
        after: FileIdentity::of(&bytes),
    }))
}

impl Review {
    pub(super) fn publish(&self, root: &Path, pair: &Pair) -> Result<()> {
        let changed = "Runtime or launcher changed during repair. Review again.";
        validate_pair(root, pair)?;
        let current = std::env::current_exe().map_err(|e| e.to_string())?;
        let permanent = root.join("bin/inkscape-mcp-launcher");
        let launcher = optional(&permanent)?.ok_or(changed)?;
        verify_launcher(
            &current,
            &FileIdentity::of(&read(&current, 128 * 1024 * 1024)?),
            &permanent,
            &launcher,
        )?;
        // Re-derive the only permitted destination, read both launcher copies
        // again, and refuse to overwrite a receipt that postdates the review.
        let (path, bytes) = pending_launcher_receipt(root, pair)?.ok_or(changed)?;
        if !bootstrap_executable(root)
            || optional(&permanent)? != Some(launcher)
            || FileIdentity::of(&bytes) != self.after
            || baseline(&path)? != self.before
        {
            return Err(changed.into());
        }
        apply_file(&path, &bytes, 0o600)
    }
}
