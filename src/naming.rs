use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub struct NamingOpts<'a> {
    /// Some(word) => rename to word_001.ext; None => keep original stems
    pub rename_word: Option<&'a str>,
    /// true => everything lands flat in out_root; false => mirror source tree
    pub collapse: bool,
    /// Some(ext) => force output extension; None => keep each file's own
    pub out_ext: Option<&'a str>,
}

/// Compute one output path per input file. Deterministic (files must arrive
/// pre-sorted), collision-safe: duplicate targets get _2, _3... suffixes.
pub fn plan_outputs(
    files: &[PathBuf],
    src_root: &Path,
    out_root: &Path,
    opts: &NamingOpts,
) -> Vec<PathBuf> {
    let pad = files.len().to_string().len().max(3);
    let mut used: HashSet<PathBuf> = HashSet::new();

    files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let ext = match opts.out_ext {
                Some(e) => e.to_string(),
                None => f
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default(),
            };
            let rel_dir = if opts.collapse {
                PathBuf::new()
            } else {
                f.parent()
                    .and_then(|p| p.strip_prefix(src_root).ok())
                    .unwrap_or_else(|| Path::new(""))
                    .to_path_buf()
            };
            let stem = match opts.rename_word {
                Some(w) => format!("{}_{:0pad$}", w, i + 1),
                None => f
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("image_{:0pad$}", i + 1)),
            };

            let mut candidate = out_root.join(&rel_dir).join(format!("{stem}.{ext}"));
            let mut n = 2;
            while !used.insert(candidate.clone()) {
                candidate = out_root.join(&rel_dir).join(format!("{stem}_{n}.{ext}"));
                n += 1;
            }
            candidate
        })
        .collect()
}
