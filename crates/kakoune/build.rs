//! Builds Kakoune's own source, in the `kakoune` submodule, with `embed.patch` and `src/embed.cc`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn main() {
    for path in ["kakoune/src", "embed.patch", "src/embed.cc"] {
        println!("cargo::rerun-if-changed={path}");
    }
    let from = Path::new("kakoune/src");
    assert!(from.join("main.cc").exists(), "Kakoune's source is missing. Run: git submodule update --init");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let source = out.join("src");
    let _ = fs::remove_dir_all(&source);
    fs::create_dir_all(&source).unwrap();
    let mut files = vec![PathBuf::from("src/embed.cc")];
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let Some(kind @ ("cc" | "hh")) = path.extension().and_then(|kind| kind.to_str()) else { continue };
        let copy = source.join(path.file_name().unwrap());
        fs::copy(&path, &copy).unwrap();
        if kind == "cc" {
            files.push(copy);
        }
    }

    let patch = env::current_dir().unwrap().join("embed.patch");
    let status = Command::new("patch").args(["-p1", "--batch", "-i"]).arg(patch).current_dir(&out).status();
    assert!(status.expect("`patch` is needed to build Kakoune").success(), "embed.patch does not apply");
    let version = out.join("version.cc");
    fs::write(
        &version,
        "namespace Kakoune { extern const char* version; const char* version = \"embedded\"; }",
    )
    .unwrap();
    files.push(version);

    // Always optimized: nobody debugs it from here, and keys should not feel slow.
    cc::Build::new()
        .cpp(true)
        .std("c++2b")
        .opt_level(2)
        .debug(false)
        .warnings(false)
        .flag_if_supported("-fsized-deallocation")
        .define("main", "kak_main")
        .include(&source)
        .files(files)
        .compile("kakoune");
}
