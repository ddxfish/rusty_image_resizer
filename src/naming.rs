use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Clean a user-typed rename word: trim whitespace and trailing separators
/// (the numbering adds its own `_`). Empty input falls back to "image".
pub fn clean_word(word: &str) -> String {
    let w = word.trim().trim_end_matches(['_', '-', '.', ' ']);
    if w.is_empty() {
        "image".into()
    } else {
        w.into()
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn rename_numbering_pads_to_three() {
        let files = vec![p("/s/b.jpg"), p("/s/a.png")];
        let outs = plan_outputs(
            &files,
            Path::new("/s"),
            Path::new("/o"),
            &NamingOpts { rename_word: Some("sail"), collapse: true, out_ext: Some("jpg") },
        );
        assert_eq!(outs, vec![p("/o/sail_001.jpg"), p("/o/sail_002.jpg")]);
    }

    #[test]
    fn padding_widens_for_big_batches() {
        let files: Vec<_> = (0..1000).map(|i| p(&format!("/s/f{i:04}.jpg"))).collect();
        let outs = plan_outputs(
            &files,
            Path::new("/s"),
            Path::new("/o"),
            &NamingOpts { rename_word: Some("x"), collapse: true, out_ext: Some("jpg") },
        );
        assert_eq!(outs[0], p("/o/x_0001.jpg"));
        assert_eq!(outs[999], p("/o/x_1000.jpg"));
    }

    #[test]
    fn collapse_collisions_get_suffixes() {
        let files = vec![p("/s/a/img.jpg"), p("/s/b/img.jpg"), p("/s/c/img.jpg")];
        let outs = plan_outputs(
            &files,
            Path::new("/s"),
            Path::new("/o"),
            &NamingOpts { rename_word: None, collapse: true, out_ext: None },
        );
        assert_eq!(outs, vec![p("/o/img.jpg"), p("/o/img_2.jpg"), p("/o/img_3.jpg")]);
    }

    #[test]
    fn structure_preserved_when_not_collapsed() {
        let files = vec![p("/s/a/deep/img.jpg"), p("/s/top.png")];
        let outs = plan_outputs(
            &files,
            Path::new("/s"),
            Path::new("/o"),
            &NamingOpts { rename_word: None, collapse: false, out_ext: None },
        );
        assert_eq!(outs, vec![p("/o/a/deep/img.jpg"), p("/o/top.png")]);
    }

    #[test]
    fn extension_forced_or_kept_lowercase() {
        let files = vec![p("/s/PHOTO.JPG")];
        let kept = plan_outputs(
            &files,
            Path::new("/s"),
            Path::new("/o"),
            &NamingOpts { rename_word: None, collapse: true, out_ext: None },
        );
        assert_eq!(kept, vec![p("/o/PHOTO.jpg")]);
        let forced = plan_outputs(
            &files,
            Path::new("/s"),
            Path::new("/o"),
            &NamingOpts { rename_word: None, collapse: true, out_ext: Some("webp") },
        );
        assert_eq!(forced, vec![p("/o/PHOTO.webp")]);
    }

    #[test]
    fn unicode_and_spaces_survive() {
        let files = vec![p("/s/påté photo.jpg"), p("/s/日本 旅行.PNG")];
        let outs = plan_outputs(
            &files,
            Path::new("/s"),
            Path::new("/o"),
            &NamingOpts { rename_word: None, collapse: true, out_ext: None },
        );
        assert_eq!(outs, vec![p("/o/påté photo.jpg"), p("/o/日本 旅行.png")]);
    }

    #[test]
    fn same_stem_different_ext_collides_when_converting() {
        // a.jpg + a.png both become a.jpg when forcing JPEG — must not overwrite
        let files = vec![p("/s/a.jpg"), p("/s/a.png")];
        let outs = plan_outputs(
            &files,
            Path::new("/s"),
            Path::new("/o"),
            &NamingOpts { rename_word: None, collapse: true, out_ext: Some("jpg") },
        );
        assert_eq!(outs, vec![p("/o/a.jpg"), p("/o/a_2.jpg")]);
    }

    #[test]
    fn paths_built_with_native_separators() {
        // expectations built via join() so this test is separator-agnostic
        let files = vec![p("/s").join("sub").join("img.jpg")];
        let outs = plan_outputs(
            &files,
            Path::new("/s"),
            Path::new("/o"),
            &NamingOpts { rename_word: None, collapse: false, out_ext: None },
        );
        assert_eq!(outs, vec![p("/o").join("sub").join("img.jpg")]);
    }

    #[test]
    fn clean_word_trims_separators() {
        assert_eq!(clean_word("tcysf_sailing_"), "tcysf_sailing");
        assert_eq!(clean_word("  boat-- "), "boat");
        assert_eq!(clean_word("dots..."), "dots");
        assert_eq!(clean_word(""), "image");
        assert_eq!(clean_word("_"), "image");
    }
}
