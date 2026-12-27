mod common;

use std::error::Error;

use cfb_model::paths::{
    apply_file_name_override, get_hash_string, get_safe_download_path, get_safe_path_name,
    percent_decode,
};
use common::TempDir;

// Ported from UtilityTests.cs / SecondPassAuditTests.cs (the Utility
// helpers that Folder/Sync depend on; the rest of Utility.cs belongs to
// the networking/download crates).

#[test]
fn safe_download_path_rejects_parent_traversal() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    assert!(get_safe_download_path(root.path(), "/folder/../outside.txt").is_err());
    Ok(())
}

#[test]
#[cfg(unix)]
fn a_literal_backslash_at_the_end_of_a_unix_root_is_preserved() -> Result<(), Box<dyn Error>> {
    let base = TempDir::new()?;
    let root = base.path().join("with-backslash\\");
    assert_eq!(
        get_safe_download_path(&root, "/file.txt")?,
        root.join("file.txt")
    );
    Ok(())
}

#[test]
fn safe_download_path_normalizes_reserved_windows_name() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let result = get_safe_download_path(root.path(), "/folder/CON.txt")?;
    assert!(result.ends_with(std::path::Path::new("folder").join("_CON.txt")));
    let root_absolute = std::path::absolute(root.path())?;
    assert!(result.starts_with(&root_absolute));
    Ok(())
}

#[test]
fn percent_decode_keeps_malformed_escapes_literal() {
    // Vectors probed from .NET Uri.UnescapeDataString: valid UTF-8
    // sequences decode, undecodable escapes stay literal (case kept).
    assert_eq!(percent_decode("/report%FF.bin"), "/report%FF.bin");
    assert_eq!(percent_decode("%ff"), "%ff");
    assert_eq!(percent_decode("%C3%A9"), "é");
    assert_eq!(percent_decode("%E2%82%AC"), "€");
    assert_eq!(percent_decode("%E2%82"), "%E2%82");
    assert_eq!(percent_decode("%C3%28"), "%C3(");
    assert_eq!(percent_decode("%C0%80"), "%C0%80");
    assert_eq!(percent_decode("%ED%A0%80"), "%ED%A0%80");
    assert_eq!(percent_decode("%41%FF%42"), "A%FFB");
    assert_eq!(percent_decode("%F0%9F%98%80"), "😀");
    assert_eq!(percent_decode("%F0%9F%28"), "%F0%9F(");
    assert_eq!(percent_decode("%25FF"), "%FF");
    assert_eq!(percent_decode("%4"), "%4");
    assert_eq!(percent_decode("%"), "%");
    assert_eq!(percent_decode("%G1"), "%G1");
    assert_eq!(percent_decode("a+b"), "a+b");
    assert_eq!(percent_decode("%%41"), "%A");
}

#[test]
fn safe_download_path_keeps_malformed_percent_escape_literal() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let result = get_safe_download_path(root.path(), "/report%FF.bin")?;
    assert_eq!(
        result.file_name().and_then(|name| name.to_str()),
        Some("report%FF.bin")
    );
    Ok(())
}

#[test]
fn safe_download_path_rejects_empty_or_whitespace_arguments() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    assert!(get_safe_download_path(std::path::Path::new(""), "/a.bin").is_err());
    assert!(get_safe_download_path(std::path::Path::new("   "), "/a.bin").is_err());
    assert!(get_safe_download_path(root.path(), "").is_err());
    assert!(get_safe_download_path(root.path(), "   ").is_err());
    Ok(())
}

#[test]
fn apply_file_name_override_preserves_cloud_directory() {
    assert_eq!(
        apply_file_name_override("/a/b/old.txt", "new.txt"),
        "/a/b/new.txt"
    );
    assert_eq!(apply_file_name_override("/a/b/old.txt", ""), "/a/b/old.txt");
    assert_eq!(
        apply_file_name_override(r"\a\b\old.txt", "new.txt"),
        "/a/b/new.txt"
    );
}

#[test]
fn safe_path_name_replaces_invalid_characters_and_protects_reserved_names() {
    assert_eq!(get_safe_path_name("report?.bin"), "report_.bin");
    assert_eq!(get_safe_path_name("COM¹.txt"), "_COM¹.txt");
    assert_eq!(get_safe_path_name("LPT².txt"), "_LPT².txt");
    assert_eq!(get_safe_path_name("COM³"), "_COM³");
    assert_eq!(get_safe_path_name("name...  "), "name");
    assert_eq!(get_safe_path_name("   "), "_");
    assert_eq!(get_safe_path_name(""), "_");
}

#[test]
fn hash_string_is_uppercase_sha256_hex() {
    assert_eq!(
        get_hash_string(""),
        "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855"
    );
    assert_eq!(
        get_hash_string("hello"),
        "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824"
    );
}
