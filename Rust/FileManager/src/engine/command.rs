// engine/command.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Builds the arguments for `7zz`.
//!
//! No shell is involved, and no name can become a switch, a list file or a wildcard:
//! names come after `--`, or inside a list file where each one is quoted, and `-spd`
//! turns wildcards off. A password is never an argument; `-p` without a value makes the
//! `a` command ask for one, and the other commands ask when they need it.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::create::{CreateRequest, Format};
use super::{Error, Result};

/// Where `7zz` puts extracted files.
pub const OUTPUT: &str = "data";

/// Above this size, names go to a list file. macOS accepts about 1 MB of arguments.
const MAX_ARGUMENT_BYTES: usize = 128 * 1024;

fn args<const N: usize>(items: [&str; N]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

/// Output goes to separate streams: `-bso` messages, `-bse` errors, `-bsp` progress.
const PROGRESS_ONLY: [&str; 4] = ["-bso0", "-bse2", "-bsp1", "-sccUTF-8"];

pub fn list(archive: &Path) -> Vec<OsString> {
    let mut out =
        args(["l", "-slt", "-bso1", "-bse2", "-bsp0", "-sccUTF-8", "-sns-", "-spd", "--"]);
    out.push(archive.into());
    out
}

pub fn test(archive: &Path) -> Vec<OsString> {
    let mut out = args(["t"]);
    out.extend(args(PROGRESS_ONLY));
    out.extend(args(["-spd", "--"]));
    out.push(archive.into());
    out
}

/// Extracts to the folder [`OUTPUT`] in the current directory, which must be private.
///
/// The folder is not given with its full path, because `7zz` replaces a `*` in this argument.
///
/// `-snl-` leaves out symbolic links. The `links` module creates them after it has checked
/// them, so `7zz` can never write through a link that came from the archive.
/// `-sns-` leaves out the extended attributes in a disk image. Without it `7zz` writes each one to
/// a file such as `name:com.apple.provenance`, which breaks the signature of an app.
/// `-aou` renames an item when the archive has two with the same name.
pub fn extract(archive: &Path, names: &[&str], list_file: &Path) -> Result<Vec<OsString>> {
    let mut out = args(["x"]);
    out.extend(args(PROGRESS_ONLY));
    out.extend(args(["-snl-", "-sns-", "-aou", "-spd", "-ssc"]));
    out.push(format!("-o{OUTPUT}").into());
    with_names(&mut out, archive, names.iter().map(OsStr::new), list_file)?;
    Ok(out)
}

/// Writes the contents of the named items to the standard output, one after the other.
pub fn contents(archive: &Path, names: &[&str], list_file: &Path) -> Result<Vec<OsString>> {
    let mut out = args(["x", "-so", "-bse2", "-bsp0", "-sccUTF-8", "-sns-", "-spd", "-ssc"]);
    with_names(&mut out, archive, names.iter().map(OsStr::new), list_file)?;
    Ok(out)
}

/// `-snl` stores symbolic links as links, which Mac apps and frameworks need.
pub fn create(request: &CreateRequest, output: &Path, list_file: &Path) -> Result<Vec<OsString>> {
    let mut out = args(["a"]);
    out.extend(args(PROGRESS_ONLY));
    out.extend(args(["-snl", "-spd"]));
    out.push(format!("-mx={}", request.level).into());
    match request.format {
        Format::SevenZip => out.push("-t7z".into()),
        // UTF-8 names, which every current program for zip archives reads.
        Format::Zip => out.extend(args(["-tzip", "-mcu=on"])),
    }
    if request.password.is_some() {
        out.push("-p".into());
        match request.format {
            Format::SevenZip if request.hide_names => out.push("-mhe=on".into()),
            Format::SevenZip => {}
            Format::Zip => out.push("-mem=AES256".into()),
        }
    }
    let names = request.sources.iter().map(|path| path.as_os_str());
    with_names(&mut out, output, names, list_file)?;
    Ok(out)
}

fn with_names<'a>(
    out: &mut Vec<OsString>,
    archive: &Path,
    names: impl Iterator<Item = &'a OsStr> + Clone,
    list_file: &Path,
) -> Result<()> {
    let size: usize = names.clone().map(|name| name.len() + 1).sum();
    let mut direct: Vec<OsString> = Vec::new();
    if size <= MAX_ARGUMENT_BYTES {
        direct.extend(names.map(OsString::from));
    } else {
        // A list file has one name per line, so names with a line break stay arguments.
        let mut text = Vec::with_capacity(size + size / 8);
        for name in names {
            let bytes = name.as_bytes();
            if bytes.contains(&b'\n') || bytes.contains(&b'\r') {
                direct.push(name.into());
            } else {
                // 7zz removes spaces around a line and then one pair of quotes.
                text.push(b'"');
                text.extend_from_slice(bytes);
                text.extend_from_slice(b"\"\n");
            }
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(list_file)
            .and_then(|mut file| file.write_all(&text))
            .map_err(Error::io(list_file))?;
        out.push("-scsUTF-8".into());
        let mut include = OsString::from("-i@");
        include.push(list_file);
        out.push(include);
    }
    out.push("--".into());
    out.push(archive.into());
    out.extend(direct);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Password;
    use std::path::PathBuf;

    fn text(args: &[OsString]) -> Vec<&str> {
        args.iter().map(|arg| arg.to_str().unwrap()).collect()
    }

    fn request() -> CreateRequest {
        CreateRequest {
            sources: vec![PathBuf::from("/a/-dash"), PathBuf::from("/a/@at")],
            output: PathBuf::from("/out/new.7z"),
            format: Format::SevenZip,
            level: 9,
            password: Some(Password::new("top secret").unwrap()),
            hide_names: true,
            replace: false,
        }
    }

    #[test]
    fn names_follow_the_end_of_the_switches() {
        let names = ["-dash", "@at", "st*r?", "new\nline", "ação"];
        let args = extract(Path::new("-a.7z"), &names, Path::new("/l")).unwrap();
        let args = text(&args);
        let end = args.iter().position(|arg| *arg == "--").unwrap();
        assert_eq!(args[end + 1], "-a.7z");
        assert_eq!(args[end + 2..], names);
        assert!(args[..end].contains(&"-spd") && args[..end].contains(&"-snl-"));
        assert!(!args.iter().any(|arg| arg.starts_with("-snld")));
    }

    #[test]
    fn a_password_is_never_an_argument() {
        for format in [Format::SevenZip, Format::Zip] {
            let request = CreateRequest { format, ..request() };
            let args = create(&request, Path::new("/t/a"), Path::new("/l")).unwrap();
            assert!(text(&args).contains(&"-p"));
            assert!(!text(&args).iter().any(|arg| arg.contains("secret")));
        }
    }

    #[test]
    fn create_switches() {
        let args = create(&request(), Path::new("/t/a"), Path::new("/l")).unwrap();
        let args = text(&args);
        assert!(args.contains(&"-mx=9") && args.contains(&"-t7z") && args.contains(&"-mhe=on"));
        assert_eq!(args[args.len() - 4..], ["--", "/t/a", "/a/-dash", "/a/@at"]);

        let zip = CreateRequest { format: Format::Zip, password: None, level: 1, ..request() };
        let args = create(&zip, Path::new("/t/a"), Path::new("/l")).unwrap();
        let args = text(&args);
        assert!(args.contains(&"-tzip") && args.contains(&"-mx=1"));
        assert!(!args.contains(&"-p") && !args.contains(&"-mhe=on"));
    }

    #[test]
    fn many_names_go_to_a_quoted_list_file() {
        let list_file = std::env::temp_dir().join(format!("list-{}", std::process::id()));
        let mut names: Vec<String> = (0..20_000).map(|n| format!("file {n} ")).collect();
        names.push("line\nbreak".into());
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let args = extract(Path::new("a"), &names, &list_file).unwrap();
        let written = fs::read_to_string(&list_file).unwrap();
        fs::remove_file(&list_file).unwrap();
        assert!(written.starts_with("\"file 0 \"\n\"file 1 \"\n"));
        assert_eq!(written.lines().count(), 20_000);
        assert_eq!(text(&args)[args.len() - 3..], ["--", "a", "line\nbreak"]);
    }
}
