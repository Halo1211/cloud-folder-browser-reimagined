//! Embeds the Windows resources (the application icon) into the binary.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // On non-Windows targets this is a no-op. On Windows a missing resource
    // compiler must fail the build: a release without the icon is a defect.
    let result = embed_resource::compile("assets/app.rc", embed_resource::NONE);
    match result {
        embed_resource::CompilationResult::Ok | embed_resource::CompilationResult::NotWindows => {}
        other => return Err(format!("could not embed the application icon: {other}").into()),
    }
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");
    Ok(())
}
