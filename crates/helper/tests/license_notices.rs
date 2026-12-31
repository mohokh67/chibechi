//! ChiBeChi.app comes with the license texts of every Rust library built into
//! it. `scripts/bundle-app.sh` copies them from `bundle/licenses`. These tests
//! make the texts again from the sources that cargo built, and fail when the
//! committed files differ, so a new or updated library cannot come without its
//! notice. To write the files anew:
//!
//!     UPDATE_LICENSE_NOTICES=1 cargo test -p chibechi-helper --test license_notices

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use serde_json::Value;

const INTRODUCTION: &str = "\
Rust libraries in ChiBeChi

ChiBeChi and its Helper have the Rust libraries below built in. Each library
has its own license. The list says which one, where the source code is, and
which of the texts after the list came with it. ChiBeChi changes none of these
libraries, so the source code at each address is the source code it uses. This
includes the libraries under the Mozilla Public License 2.0 (MPL-2.0).

The Rust standard library is also built in. Its notices are in
Rust-standard-library.html, next to this file.
";

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn output_of(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program)
        .args(arguments)
        .current_dir(repository_root())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{program} {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Fails when `bundle/licenses/<name>` is not `expected`, or writes it when
/// `UPDATE_LICENSE_NOTICES` is set.
fn check_file(name: &str, expected: &str) {
    let path = repository_root().join("bundle/licenses").join(name);
    if env::var_os("UPDATE_LICENSE_NOTICES").is_some() {
        fs::write(&path, expected).unwrap();
    }
    assert!(
        fs::read_to_string(&path).is_ok_and(|text| text == expected),
        "bundle/licenses/{name} is out of date. Write it anew and commit it:\n  \
         UPDATE_LICENSE_NOTICES=1 cargo test -p chibechi-helper --test license_notices"
    );
}

/// "name version" of each library linked into the app or the Helper, without
/// ChiBeChi's own crates. Build scripts, procedural macros and libraries of
/// other systems are not in the programs, so they are not in the list.
fn linked_libraries() -> BTreeSet<String> {
    output_of(
        env!("CARGO"),
        &[
            "tree",
            "--locked",
            "--package=chibechi",
            "--package=chibechi-helper",
            "--edges=normal,no-proc-macro",
            "--target=aarch64-apple-darwin",
            "--prefix=none",
            "--format={p}",
        ],
    )
    .lines()
    .filter_map(|line| {
        let (name, rest) = line.split_once(" v")?;
        Some(format!("{name} {}", rest.split(' ').next()?))
    })
    .filter(|library| !library.starts_with("chibechi"))
    .collect()
}

/// Every file in `folder` and the folders in it, in a fixed order.
fn files_in(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(files_in(&path));
        } else {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// If a file of a library, such as `LICENSE-MIT` or `licenses/zlib.txt`, holds
/// a license or a copyright notice.
fn is_notice(path: &Path) -> bool {
    let name = path.to_str().unwrap().to_lowercase();
    let words = ["licen", "copying", "copyright", "notice", "third"];
    words.iter().any(|word| name.contains(word))
        && !name.ends_with(".rs")
        && !name.ends_with(".svg")
}

/// The license texts of a library: the ones in its own folder, and the ones
/// that `bundle/licenses/upstream` has for its repository.
fn notices(package: &Value) -> Vec<PathBuf> {
    let folder = Path::new(package["manifest_path"].as_str().unwrap())
        .parent()
        .unwrap();
    let mut notices = files_in(folder);
    notices.retain(|file| is_notice(file.strip_prefix(folder).unwrap()));

    // https://github.com/<owner>/<repository>
    let repository = package["repository"].as_str().unwrap_or_default();
    let mut parts = repository.trim_end_matches(".git").split('/').skip(3);
    if let (Some(owner), Some(name)) = (parts.next(), parts.next()) {
        let upstream = repository_root().join("bundle/licenses/upstream");
        notices.extend(files_in(&upstream.join(owner).join(name)));
    }
    notices
}

/// Where the source code of a library is.
fn source(package: &Value) -> String {
    let source = package["source"].as_str().unwrap();
    match source.strip_prefix("git+") {
        Some(git) => {
            let (address, commit) = git.split_once('#').unwrap();
            format!("{}, commit {commit}", address.split('?').next().unwrap())
        }
        None => format!(
            "https://crates.io/crates/{}/{}",
            package["name"].as_str().unwrap(),
            package["version"].as_str().unwrap()
        ),
    }
}

#[test]
fn the_app_has_the_license_texts_of_every_library_built_into_it() {
    let metadata: Value = serde_json::from_str(&output_of(
        env!("CARGO"),
        &[
            "metadata",
            "--locked",
            "--format-version=1",
            "--filter-platform=aarch64-apple-darwin",
        ],
    ))
    .unwrap();
    let mut missing = linked_libraries();
    let mut list = String::new();
    let mut texts: Vec<String> = Vec::new();

    // cargo lists the packages by name and version.
    for package in metadata["packages"].as_array().unwrap() {
        let name = package["name"].as_str().unwrap();
        let library = format!("{name} {}", package["version"].as_str().unwrap());
        if !missing.contains(&library) {
            continue;
        }
        let notices = notices(package);
        if notices.is_empty() {
            continue; // It stays in `missing`.
        }
        missing.remove(&library);
        let license = package["license"].as_str().unwrap_or("see its text");
        writeln!(list, "\n{library}").unwrap();
        writeln!(list, "  License: {license}").unwrap();
        writeln!(list, "  Source: {}", source(package)).unwrap();
        for notice in notices {
            let text = fs::read_to_string(&notice).unwrap().replace('\r', "");
            // Many libraries have the same text: print it once.
            let number = texts.iter().position(|known| *known == text);
            let number = number.unwrap_or_else(|| {
                texts.push(text);
                texts.len() - 1
            });
            let file = notice.file_name().unwrap().to_str().unwrap();
            writeln!(list, "  Text {}: {file}", number + 1).unwrap();
        }
    }
    assert!(
        missing.is_empty(),
        "no license text found for {missing:?}. Put the text from the library's \
         repository in bundle/licenses/upstream/<owner>/<repository>/ (see docs/agents/release.md)"
    );

    let mut file = format!("{INTRODUCTION}{list}");
    for (index, text) in texts.iter().enumerate() {
        let line = "=".repeat(78);
        write!(
            file,
            "\n{line}\nText {}\n{line}\n\n{}\n",
            index + 1,
            text.trim_end()
        )
        .unwrap();
    }
    check_file("Rust-libraries.txt", &file);
}

#[test]
fn the_app_has_the_notices_of_the_rust_standard_library() {
    // Each Rust version has its own notices. The app is built with the one CI
    // pins, so another version on this Mac says nothing about the file.
    let workflow = fs::read_to_string(repository_root().join(".github/workflows/ci.yml")).unwrap();
    let version = output_of("rustc", &["--version"]);
    let version = version.split(' ').nth(1).unwrap();
    if !workflow.contains(&format!("RUST_TOOLCHAIN: \"{version}\"")) {
        eprintln!("skipped: Rust {version} is not the version in ci.yml");
        return;
    }

    let sysroot = output_of("rustc", &["--print=sysroot"]);
    let notices = Path::new(sysroot.trim()).join("share/doc/rust/COPYRIGHT-library.html");
    check_file(
        "Rust-standard-library.html",
        &fs::read_to_string(notices).unwrap(),
    );
}
