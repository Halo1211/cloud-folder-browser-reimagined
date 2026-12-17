//! Embeds the Windows resources (the application icon) into the binary.

fn main() {
    // On non-Windows targets this is a no-op. A missing resource compiler is
    // reported as a warning instead of failing the whole build.
    let result = embed_resource::compile("assets/app.rc", embed_resource::NONE);
    match result {
        embed_resource::CompilationResult::Ok | embed_resource::CompilationResult::NotWindows => {}
        other => println!("cargo:warning=could not embed the application icon: {other}"),
    }
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");
}
