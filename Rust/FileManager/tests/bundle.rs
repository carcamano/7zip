// tests/bundle.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Builds the app with `make-app.sh` and reads its `Info.plist` with `plutil` of macOS.

use std::path::Path;
use std::process::Command;

/// Extensions that no type of macOS 27 has, so the app has to declare them.
const IMPORTED: &str = "001 arj chm deb esd lha lzh lzma msi qcow2 rar rpm squashfs swm tzst udf \
    vdi vhd vhdx vmdk wim zipx zst";

/// Types of macOS for 7z, zip, tar, gz, tgz, bz2, tbz2, xz, txz, cab, iso and dmg.
const SYSTEM: &str = "org.7-zip.7-zip-archive public.zip-archive public.tar-archive \
    org.gnu.gnu-zip-archive org.gnu.gnu-zip-tar-archive public.bzip2-archive \
    public.tar-bzip2-archive org.tukaani.xz-archive org.tukaani.tar-xz-archive com.microsoft.cab \
    public.iso-image com.apple.disk-image-udif";

/// The value at a key path. A list or dictionary gives the number of its items or its keys.
fn value(plist: &Path, key: &str) -> Option<String> {
    let output = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(plist)
        .output()
        .unwrap();
    output.status.success().then(|| String::from_utf8(output.stdout).unwrap().trim().to_owned())
}

fn list(plist: &Path, key: &str) -> Vec<String> {
    let count: usize = value(plist, key).unwrap_or_default().parse().unwrap_or(0);
    (0..count).map(|index| value(plist, &format!("{key}.{index}")).unwrap()).collect()
}

#[test]
fn the_app_offers_to_open_archives_but_is_not_the_default() {
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("bundle");
    let output = Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/make-app.sh"))
        .env("CARGO_TARGET_DIR", &target)
        .env("BINARY", env!("CARGO_BIN_EXE_sevenzip-mac-gui"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let plist = target.join("7-Zip Mac GUI.app/Contents/Info.plist");

    assert_eq!(value(&plist, "CFBundleDocumentTypes").as_deref(), Some("1"));
    let document = "CFBundleDocumentTypes.0";
    let entry = |key: &str| value(&plist, &format!("{document}.{key}"));
    assert_eq!(entry("CFBundleTypeRole").as_deref(), Some("Viewer"));
    assert_eq!(entry("LSHandlerRank").as_deref(), Some("Alternate"));

    let offered = list(&plist, &format!("{document}.LSItemContentTypes"));
    for name in SYSTEM.split_whitespace() {
        assert!(offered.iter().any(|offer| offer == name), "{name}");
    }
    let mut extensions = Vec::new();
    let count = value(&plist, "UTImportedTypeDeclarations").unwrap().parse().unwrap();
    for index in 0..count {
        let declaration = format!("UTImportedTypeDeclarations.{index}");
        let name = value(&plist, &format!("{declaration}.UTTypeIdentifier")).unwrap();
        assert!(offered.contains(&name), "{name}");
        // The dot is part of the key.
        let tags = "UTTypeTagSpecification.public\\.filename-extension";
        extensions.extend(list(&plist, &format!("{declaration}.{tags}")));
    }
    extensions.sort();
    assert_eq!(extensions, IMPORTED.split_whitespace().collect::<Vec<_>>());
}
