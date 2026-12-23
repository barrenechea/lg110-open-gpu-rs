use std::error::Error;
use std::fs;
use std::path::Path;

use crate::gen_isa::sha256_hex;

pub(crate) const CLOSED_DIR: &str = "vendor/proprietary";
pub(crate) const CLOSED_FILES_TSV: &str = "truth/rules/closed-files.tsv";
const CLOSED_FILES_SHA256: &str =
    "59e63522c748b8a9b6c98605a5856011a51699739dbd723594a653ce11e24f57";

/// Returns the name of the closed file a gate needs.
pub(crate) fn file_needed_by(repo: &Path, gate: &str) -> Result<String, Box<dyn Error>> {
    let table = fs::read(repo.join(CLOSED_FILES_TSV))
        .map_err(|err| format!("{CLOSED_FILES_TSV}: {err}"))?;
    if sha256_hex(&table) != CLOSED_FILES_SHA256 {
        return Err(format!("{CLOSED_FILES_TSV} differs from its pinned sha256").into());
    }
    let table = String::from_utf8(table)?;
    table
        .lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| {
            let mut cells = line.split('\t');
            let file = cells.next()?;
            let needed_by = cells.nth(2)?;
            needed_by
                .split(',')
                .any(|id| id == gate)
                .then(|| file.to_owned())
        })
        .ok_or_else(|| format!("{CLOSED_FILES_TSV} has no file for {gate}").into())
}
