// Build-time helper that compiles one C program into a Windows executable.
//
// The `cc` crate locates the host toolchain (MSVC or a GNU-style compiler) and
// prepares its environment. This module adds the executable-specific flags and
// keeps the output inside `OUT_DIR` so parallel builds never share an object
// file. The caller still verifies the PE machine type.

use std::fs;
use std::path::{Path, PathBuf};

pub struct Spec<'a> {
    pub name: &'a str,
    pub source: &'a Path,
    pub out_dir: &'a Path,
    pub target: &'a str,
    pub libs: &'a [&'a str],
}

fn file_name(path: &Path) -> &std::ffi::OsStr {
    path.file_name()
        .unwrap_or_else(|| panic!("path has no file name: {}", path.display()))
}

pub fn build(spec: &Spec<'_>) -> PathBuf {
    let output_dir = spec.out_dir.join(spec.name);
    fs::create_dir_all(&output_dir)
        .unwrap_or_else(|e| panic!("could not create {}: {e}", output_dir.display()));

    let exe = output_dir.join(format!("{}.exe", spec.name));
    let object = output_dir.join(format!("{}.obj", spec.name));
    // Compile from a copy so every compiler argument is a plain relative name.
    // This avoids quoting problems when the repository path contains spaces.
    let source = output_dir.join(format!("{}.c", spec.name));
    drop(fs::remove_file(&exe));
    drop(fs::remove_file(&object));
    fs::copy(spec.source, &source).unwrap_or_else(|e| {
        panic!(
            "could not copy {} to {}: {e}",
            spec.source.display(),
            source.display()
        )
    });

    let mut build = cc::Build::new();
    build
        .target(spec.target)
        .opt_level(2)
        .warnings(true)
        .debug(false)
        .cargo_metadata(false)
        .out_dir(&output_dir);
    let tool = build.get_compiler();
    let mut cmd = tool.to_command();
    cmd.current_dir(&output_dir);

    if tool.is_like_msvc() {
        cmd.arg("/nologo")
            .arg("/O2")
            .arg("/W4")
            .arg("/Brepro")
            .arg(format!("/Fo:{}", file_name(&object).to_string_lossy()))
            .arg(format!("/Fe:{}", file_name(&exe).to_string_lossy()))
            .arg(file_name(&source))
            .args(spec.libs.iter().map(|lib| format!("{lib}.lib")))
            .arg("/link")
            .arg("/subsystem:windows");
    } else if tool.is_like_gnu() || tool.is_like_clang() {
        cmd.arg("-O2")
            .arg("-s")
            .arg("-mwindows")
            .arg(file_name(&source))
            .arg("-o")
            .arg(file_name(&exe))
            .args(spec.libs.iter().map(|lib| format!("-l{lib}")));
        // MinGW/binutils honours this for reproducible output; MSVC uses /Brepro.
        cmd.env("SOURCE_DATE_EPOCH", "315532800");
    } else {
        panic!(
            "unsupported C compiler for {}: {}",
            spec.name,
            tool.path().display()
        );
    }

    let output = cmd
        .output()
        .unwrap_or_else(|e| panic!("could not start C compiler {}: {e}", tool.path().display()));
    drop(fs::remove_file(&source));
    drop(fs::remove_file(&object));

    assert!(
        output.status.success(),
        "C compiler {} failed for {} ({}):\nstdout:\n{}\nstderr:\n{}",
        tool.path().display(),
        spec.source.display(),
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        exe.is_file(),
        "C compiler did not produce {}",
        exe.display()
    );
    exe
}
