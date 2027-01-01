fn main() {
    link_apple_runtime();
    tauri_build::build();
}

/// On a Mac, links the helper library of Apple's compiler. English Plus's Metal code asks for the version of macOS with
/// a function from it, and Rust doesn't link it by itself.
fn link_apple_runtime() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let asked = std::process::Command::new("clang").arg("--print-resource-dir").output();
    let folder = asked.ok().filter(|o| o.status.success()).and_then(|o| String::from_utf8(o.stdout).ok());
    let library = folder.map(|f| std::path::Path::new(f.trim()).join("lib/darwin/libclang_rt.osx.a"));
    match library.filter(|l| l.is_file()) {
        Some(library) => println!("cargo:rustc-link-arg={}", library.display()),
        None => println!("cargo:warning=clang's libclang_rt.osx.a was not found; linking may fail"),
    }
}
