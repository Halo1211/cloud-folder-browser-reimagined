//! Embeds the Windows application icon and file version into the binary.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // On non-Windows targets this is a no-op. On Windows a missing resource
    // compiler must fail the build: a release without the icon is a defect.
    let out_dir =
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR is missing")?);
    std::fs::write(
        out_dir.join("app_version.h"),
        concat!(
            "#define CFB_FILE_VERSION ",
            env!("CARGO_PKG_VERSION_MAJOR"),
            ",",
            env!("CARGO_PKG_VERSION_MINOR"),
            ",",
            env!("CARGO_PKG_VERSION_PATCH"),
            ",0\n",
            "#define CFB_PRODUCT_VERSION \"",
            env!("CARGO_PKG_VERSION"),
            "\"\n",
        ),
    )?;
    let result = embed_resource::compile(
        "assets/app.rc",
        embed_resource::ParamsIncludeDirs([out_dir]),
    );
    match result {
        embed_resource::CompilationResult::Ok | embed_resource::CompilationResult::NotWindows => {}
        other => return Err(format!("could not embed the application icon: {other}").into()),
    }
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");
    Ok(())
}
