//! Packaging and installation (SEC-016): the archive is versioned and checksummed, installs and
//! uninstalls offline under a prefix, and never edits a profile or anything outside it.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sypkg-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sh(script: &str, args: &[&str], env_home: &Path) -> (i32, String) {
    let o = Command::new("sh")
        .arg(script)
        .args(args)
        .env("HOME", env_home)
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr),
    )
}

fn scripts() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts")
}

/// Builds an archive from the test binaries and unpacks it; returns the unpacked directory.
fn archive(out: &Path, version: &str) -> PathBuf {
    let bin_dir = Path::new(env!("CARGO_BIN_EXE_seyald"))
        .parent()
        .unwrap()
        .to_path_buf();
    let (c, o) = sh(
        scripts().join("package.sh").to_str().unwrap(),
        &[
            "--bin-dir",
            bin_dir.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--version",
            version,
        ],
        out,
    );
    assert_eq!(c, 0, "{o}");
    let tgz = o
        .lines()
        .rev()
        .find(|l| l.trim().ends_with(".tar.gz"))
        .unwrap()
        .trim()
        .to_string();
    // The checksum file beside it verifies the archive.
    let sum = std::fs::read_to_string(format!("{tgz}.sha256")).unwrap();
    let want = sum.split_whitespace().next().unwrap();
    let got = Command::new("shasum")
        .args(["-a", "256", &tgz])
        .output()
        .or_else(|_| Command::new("sha256sum").arg(&tgz).output())
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&got.stdout)
            .split_whitespace()
            .next()
            .unwrap(),
        want
    );
    let un = out.join(format!("unpack-{version}"));
    std::fs::create_dir_all(&un).unwrap();
    assert!(
        Command::new("tar")
            .args(["-xzf", &tgz, "-C", un.to_str().unwrap()])
            .status()
            .unwrap()
            .success()
    );
    std::fs::read_dir(&un)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

fn digest(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap()
}

#[test]
fn install_and_uninstall_are_offline_verified_reversible_and_touch_nothing_else() {
    let work = tmp("main");
    let home = work.join("home");
    std::fs::create_dir_all(home.join(".config/fish")).unwrap();
    // Shell profiles that must come out byte for byte the same.
    let profiles: Vec<PathBuf> = [
        ".zshrc",
        ".bashrc",
        ".profile",
        ".zprofile",
        ".config/fish/config.fish",
    ]
    .iter()
    .map(|p| home.join(p))
    .collect();
    for p in &profiles {
        std::fs::write(p, format!("# mine {}\nexport PATH=$PATH\n", p.display())).unwrap();
    }
    let before: Vec<Vec<u8>> = profiles.iter().map(|p| digest(p)).collect();
    let data = home.join(".local/state/seyal-next");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("work.json"), "keep me").unwrap();

    let a1 = archive(&work, "9.1.0");
    assert!(a1.join("SHA256SUMS").exists() && a1.join("VERSION").exists());
    let prefix = work.join("prefix");
    let install = a1.join("install.sh");
    let (c, o) = sh(
        install.to_str().unwrap(),
        &["--prefix", prefix.to_str().unwrap(), "--dry-run"],
        &home,
    );
    assert_eq!(c, 0, "{o}");
    assert!(!prefix.exists(), "a dry run writes nothing");
    let (c, o) = sh(
        install.to_str().unwrap(),
        &["--prefix", prefix.to_str().unwrap()],
        &home,
    );
    assert_eq!(c, 0, "{o}");
    assert!(o.contains("no profile was changed"), "{o}");
    for cmd in ["seyald", "seyalctl", "seyal-mcp"] {
        let link = prefix.join("bin").join(cmd);
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            std::fs::read_link(&link)
                .unwrap()
                .starts_with(prefix.join("lib/seyal-core/9.1.0"))
        );
        assert_ne!(
            std::fs::metadata(&link).unwrap().permissions().mode() & 0o111,
            0
        );
    }
    // The installed command runs.
    let v = Command::new(prefix.join("bin/seyalctl"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&v.stdout).starts_with("seyalctl "),
        "{:?}",
        v
    );
    // Reinstalling is harmless, and an upgrade switches the links while the old version stays.
    assert_eq!(
        sh(
            install.to_str().unwrap(),
            &["--prefix", prefix.to_str().unwrap()],
            &home
        )
        .0,
        0
    );
    let a2 = archive(&work, "9.2.0");
    let (c, o) = sh(
        a2.join("install.sh").to_str().unwrap(),
        &["--prefix", prefix.to_str().unwrap()],
        &home,
    );
    assert_eq!(c, 0, "{o}");
    assert!(
        std::fs::read_link(prefix.join("bin/seyald"))
            .unwrap()
            .starts_with(prefix.join("lib/seyal-core/9.2.0"))
    );
    assert!(prefix.join("lib/seyal-core/9.1.0/bin/seyald").exists());
    // Shell profiles, and the user's data, are exactly as they were.
    for (p, b) in profiles.iter().zip(&before) {
        assert_eq!(&digest(p), b, "{} changed", p.display());
    }
    assert_eq!(
        std::fs::read_to_string(data.join("work.json")).unwrap(),
        "keep me"
    );
    // Uninstall one version, then the rest; links we made go, data stays.
    let un = scripts().join("uninstall.sh");
    let (c, o) = sh(
        un.to_str().unwrap(),
        &[
            "--prefix",
            prefix.to_str().unwrap(),
            "--version",
            "9.1.0",
            "--dry-run",
        ],
        &home,
    );
    assert_eq!(c, 0, "{o}");
    assert!(
        prefix.join("lib/seyal-core/9.1.0").exists(),
        "dry run removes nothing"
    );
    assert_eq!(
        sh(
            un.to_str().unwrap(),
            &["--prefix", prefix.to_str().unwrap(), "--version", "9.1.0"],
            &home
        )
        .0,
        0
    );
    assert!(
        !prefix.join("lib/seyal-core/9.1.0").exists()
            && prefix.join("lib/seyal-core/9.2.0").exists()
    );
    assert!(
        prefix.join("bin/seyald").exists(),
        "the live version's links stay"
    );
    assert_eq!(
        sh(
            un.to_str().unwrap(),
            &["--prefix", prefix.to_str().unwrap()],
            &home
        )
        .0,
        0
    );
    assert!(!prefix.join("lib/seyal-core").exists());
    for cmd in ["seyald", "seyalctl", "seyal-mcp"] {
        assert!(
            std::fs::symlink_metadata(prefix.join("bin").join(cmd)).is_err(),
            "{cmd} link left behind"
        );
    }
    for (p, b) in profiles.iter().zip(&before) {
        assert_eq!(&digest(p), b);
    }
    assert_eq!(
        std::fs::read_to_string(data.join("work.json")).unwrap(),
        "keep me"
    );
    // Uninstalling when nothing is installed is not an error.
    assert_eq!(
        sh(
            un.to_str().unwrap(),
            &["--prefix", prefix.to_str().unwrap()],
            &home
        )
        .0,
        0
    );
}

#[test]
fn a_tampered_archive_is_refused_and_a_foreign_command_is_never_replaced() {
    let work = tmp("tamper");
    let home = work.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let a = archive(&work, "9.3.0");
    let prefix = work.join("prefix");
    // Tamper with one binary after packaging: nothing is installed.
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(a.join("bin/seyald"))
        .unwrap();
    std::io::Write::write_all(&mut f, b"X").unwrap();
    drop(f);
    let (c, o) = sh(
        a.join("install.sh").to_str().unwrap(),
        &["--prefix", prefix.to_str().unwrap()],
        &home,
    );
    assert_ne!(c, 0);
    assert!(o.contains("checksum mismatch") && !prefix.exists(), "{o}");
    // A relative prefix and a missing checksum list are refused too.
    assert_eq!(
        sh(
            a.join("install.sh").to_str().unwrap(),
            &["--prefix", "rel"],
            &home
        )
        .0,
        2
    );
    std::fs::remove_file(a.join("SHA256SUMS")).unwrap();
    assert_ne!(
        sh(
            a.join("install.sh").to_str().unwrap(),
            &["--prefix", prefix.to_str().unwrap()],
            &home
        )
        .0,
        0
    );
    // A command of the same name that is not ours stays; the new binary is still installed.
    let b = archive(&work, "9.4.0");
    std::fs::create_dir_all(prefix.join("bin")).unwrap();
    std::fs::write(prefix.join("bin/seyalctl"), "#!/bin/sh\necho mine\n").unwrap();
    let (c, o) = sh(
        b.join("install.sh").to_str().unwrap(),
        &["--prefix", prefix.to_str().unwrap()],
        &home,
    );
    assert_eq!(c, 0, "{o}");
    assert!(o.contains("kept existing"), "{o}");
    assert_eq!(
        std::fs::read_to_string(prefix.join("bin/seyalctl")).unwrap(),
        "#!/bin/sh\necho mine\n"
    );
    assert!(prefix.join("lib/seyal-core/9.4.0/bin/seyalctl").exists());
    // Uninstall leaves the foreign file alone.
    assert_eq!(
        sh(
            scripts().join("uninstall.sh").to_str().unwrap(),
            &["--prefix", prefix.to_str().unwrap()],
            &home
        )
        .0,
        0
    );
    assert!(prefix.join("bin/seyalctl").exists());
}

// ------------------------------------------------------------------ SEC-017

fn keygen(dir: &Path, name: &str) -> (PathBuf, String) {
    let key = dir.join(name);
    let ok = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "release", "-f"])
        .arg(&key)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(ok, "ssh-keygen is needed for this test");
    let public = std::fs::read_to_string(format!("{}.pub", key.display())).unwrap();
    (key, public.trim().to_string())
}

#[test]
fn a_release_is_signed_checked_for_channel_version_files_and_state_schema_offline() {
    use serde_json::{Value, json};
    let work = tmp("update");
    let home = work.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let (key, public) = keygen(&work, "relkey");
    let (other_key, _) = keygen(&work, "evilkey");
    let signers = work.join("allowed_signers");
    std::fs::write(&signers, format!("seyal-release {public}\n")).unwrap();
    let rt = seyal_core::runtime::Runtime::new();
    rt.call("files.roots", json!({"set": [work.to_str().unwrap()]}))
        .unwrap();
    let a = archive(&work, "99.0.0");
    let tgz = work.join("seyal-core-99.0.0-x.tar.gz");
    let src = std::fs::read_dir(&work)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.to_string_lossy().ends_with(".tar.gz") && p.to_string_lossy().contains("99.0.0")
        })
        .unwrap();
    std::fs::copy(&src, &tgz).unwrap();
    let _ = a;
    let sign = |channel: &str, schema: &str, key: &Path, out: &str| -> PathBuf {
        let o = work.join(out);
        let (c, m) = sh(
            scripts().join("sign-release.sh").to_str().unwrap(),
            &[
                "--key",
                key.to_str().unwrap(),
                "--channel",
                channel,
                "--state-schema",
                schema,
                "--out",
                o.to_str().unwrap(),
                tgz.to_str().unwrap(),
            ],
            &home,
        );
        assert_eq!(c, 0, "{m}");
        o
    };
    let check = |dir: &Path, extra: Value| -> Value {
        let mut p = json!({"manifest": dir.join("manifest.json"), "signature": dir.join("manifest.json.sig"),
            "allowed_signers": signers, "files": [tgz]});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        rt.call("update.check", p).unwrap()
    };
    // A good stable release: newer, signed by the pinned key, files match, same state schema.
    let good = sign("stable", "3", &key, "good");
    let r = check(&good, json!({}));
    assert_eq!(r["signature"]["good"], true, "{r}");
    assert_eq!(r["signature"]["trust"], "given", "{r}");
    // Without `allowed_signers` only the built-in keys count, and this throwaway key is not one.
    let r2 = rt
        .call(
            "update.check",
            json!({"manifest": good.join("manifest.json"), "signature": good.join("manifest.json.sig")}),
        )
        .unwrap();
    assert_eq!(r2["signature"]["good"], false, "{r2}");
    assert_eq!(
        (
            r["newer"].clone(),
            r["files_ok"].clone(),
            r["install_allowed"].clone()
        ),
        (json!(true), json!(true), json!(true))
    );
    assert_eq!(r["installs"], false);
    assert_eq!(r["network"], false);
    assert!(
        r["restart_impact"]["note"]
            .as_str()
            .unwrap()
            .contains("restart")
    );
    // A newer state schema needs a migration with a backup, and says so; an older one is refused.
    let r = check(&sign("stable", "4", &key, "s4"), json!({}));
    assert!(
        r["state"]["migration"].as_str().unwrap().contains("backup"),
        "{r}"
    );
    assert_eq!(r["install_allowed"], true);
    let r = check(&sign("stable", "1", &key, "s1"), json!({}));
    assert_eq!(r["state"]["compatible"], false);
    assert_eq!(r["install_allowed"], false);
    // Preview releases are not offered to someone on stable, but are once they opt in.
    let pre = sign("preview", "3", &key, "pre");
    let r = check(&pre, json!({}));
    assert_eq!(r["channel"]["allowed"], false);
    assert!(
        r["why_not"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == "channel not opted in")
    );
    rt.call("update.channel", json!({"set":"preview"})).unwrap();
    assert_eq!(check(&pre, json!({}))["install_allowed"], true);
    rt.call("update.channel", json!({"set":"stable"})).unwrap();
    // A signature by another key, a changed manifest, a missing signature, a different namespace.
    let evil = sign("stable", "3", &other_key, "evil");
    assert_eq!(check(&evil, json!({}))["signature"]["good"], false);
    let tampered = work.join("tampered");
    std::fs::create_dir_all(&tampered).unwrap();
    let text = std::fs::read_to_string(good.join("manifest.json"))
        .unwrap()
        .replace("99.0.0", "99.0.1");
    std::fs::write(tampered.join("manifest.json"), text).unwrap();
    std::fs::copy(
        good.join("manifest.json.sig"),
        tampered.join("manifest.json.sig"),
    )
    .unwrap();
    let r = check(&tampered, json!({}));
    assert_eq!(
        (r["signature"]["good"].clone(), r["install_allowed"].clone()),
        (json!(false), json!(false))
    );
    let r = rt
        .call(
            "update.check",
            json!({"manifest": good.join("manifest.json")}),
        )
        .unwrap();
    assert_eq!(r["signature"]["good"], false, "unsigned is not installable");
    assert_eq!(r["install_allowed"], false);
    let wrong_ns = work.join("ns");
    std::fs::create_dir_all(&wrong_ns).unwrap();
    std::fs::copy(good.join("manifest.json"), wrong_ns.join("manifest.json")).unwrap();
    assert!(
        Command::new("ssh-keygen")
            .args([
                "-Y",
                "sign",
                "-f",
                key.to_str().unwrap(),
                "-n",
                "something-else"
            ])
            .arg(wrong_ns.join("manifest.json"))
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(
        check(&wrong_ns, json!({}))["signature"]["good"],
        false,
        "a signature for another purpose does not count"
    );
    // A downloaded file that is not the one listed, and a build that is not newer.
    std::fs::write(&tgz, b"not the archive").unwrap();
    let r = check(&good, json!({}));
    assert_eq!(
        (r["files_ok"].clone(), r["install_allowed"].clone()),
        (json!(false), json!(false))
    );
    let old = work.join("old");
    std::fs::create_dir_all(&old).unwrap();
    let mf = std::fs::read_to_string(good.join("manifest.json"))
        .unwrap()
        .replace("99.0.0", "0.0.1");
    std::fs::write(old.join("manifest.json"), &mf).unwrap();
    assert!(
        Command::new("ssh-keygen")
            .args([
                "-Y",
                "sign",
                "-f",
                key.to_str().unwrap(),
                "-n",
                "seyal-release"
            ])
            .arg(old.join("manifest.json"))
            .output()
            .unwrap()
            .status
            .success()
    );
    let r = rt.call("update.check", json!({"manifest": old.join("manifest.json"), "signature": old.join("manifest.json.sig"), "allowed_signers": signers})).unwrap();
    assert_eq!(
        (
            r["signature"]["good"].clone(),
            r["newer"].clone(),
            r["install_allowed"].clone()
        ),
        (json!(true), json!(false), json!(false))
    );
    // Files outside the authorized roots are never read.
    assert_eq!(
        rt.call("update.check", json!({"manifest": "/etc/hosts"}))
            .unwrap_err()
            .code,
        "denied"
    );
}

// ------------------------------------------------------------------ SEC-018

#[test]
fn every_archive_carries_an_sbom_notices_and_provenance_that_match_what_it_ships() {
    use serde_json::Value;
    let work = tmp("sbom");
    let a = archive(&work, "9.5.0");
    for f in [
        "SBOM.cdx.json",
        "THIRD_PARTY_NOTICES.txt",
        "PROVENANCE.json",
    ] {
        assert!(a.join(f).exists(), "{f}");
    }
    // They are covered by the checksum list the installer verifies.
    let sums = std::fs::read_to_string(a.join("SHA256SUMS")).unwrap();
    for f in [
        "SBOM.cdx.json",
        "THIRD_PARTY_NOTICES.txt",
        "PROVENANCE.json",
        "bin/seyald",
    ] {
        assert!(
            sums.lines().any(|l| l.ends_with(f)),
            "{f} not in SHA256SUMS"
        );
    }
    let sbom: Value =
        serde_json::from_slice(&std::fs::read(a.join("SBOM.cdx.json")).unwrap()).unwrap();
    assert_eq!(
        (sbom["bomFormat"].clone(), sbom["specVersion"].clone()),
        ("CycloneDX".into(), "1.5".into())
    );
    let comps = sbom["components"].as_array().unwrap();
    assert!(comps.len() > 40, "{}", comps.len());
    // Every crate in the shipped graph is there with a version, purl and a license or a flag.
    let lock =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.lock")).unwrap();
    for name in [
        "serde",
        "serde_json",
        "sha2",
        "portable-pty",
        "libghostty-vt",
        "libghostty-vt-sys",
        "regex",
    ] {
        assert!(lock.contains(&format!("name = \"{name}\"")));
        assert!(comps.iter().any(|c| c["name"] == name && c["purl"].as_str().unwrap().starts_with("pkg:cargo/")), "{name} missing from the SBOM");
    }
    for c in comps {
        let crate_entry = c["purl"].is_string();
        if crate_entry {
            assert!(c["version"].is_string());
            assert!(
                !c["licenses"].as_array().unwrap().is_empty(),
                "{} has no declared license: it must be reviewed",
                c["name"]
            );
        }
    }
    // The terminal engine and the code built into it, outside Cargo.lock, are listed with a pinned
    // identity, and the licence texts of what is linked are shipped.
    let notices = std::fs::read_to_string(a.join("THIRD_PARTY_NOTICES.txt")).unwrap();
    let engine = |name: &str| {
        comps
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("{name}, part of the terminal engine, is not listed"))
    };
    assert_eq!(engine("ghostty")["version"].as_str().unwrap().len(), 40);
    for name in ["ghostty", "simdutf", "highway", "wuffs", "uucode"] {
        let version = engine(name)["version"].as_str().unwrap();
        let shown = if version.len() == 40 {
            &version[..12]
        } else {
            version
        };
        let used = format!("{name} {shown}");
        assert!(notices.contains(&used), "no licence text for {used}");
    }
    for name in ["highway", "wuffs", "uucode"] {
        assert_eq!(
            engine(name)["hashes"][0]["content"].as_str().unwrap().len(),
            64,
            "{name}"
        );
    }
    let prov: Value =
        serde_json::from_slice(&std::fs::read(a.join("PROVENANCE.json")).unwrap()).unwrap();
    assert!(
        prov["review"]["independent_review"]
            .as_str()
            .unwrap()
            .contains("not performed")
    );
    // The recorded hashes are those of the files in the archive.
    let sha = |p: &Path| -> String {
        let o = Command::new("shasum")
            .args(["-a", "256"])
            .arg(p)
            .output()
            .or_else(|_| Command::new("sha256sum").arg(p).output())
            .unwrap();
        String::from_utf8_lossy(&o.stdout)
            .split_whitespace()
            .next()
            .unwrap()
            .to_string()
    };
    for b in ["seyald", "seyalctl", "seyal-mcp"] {
        assert_eq!(
            prov["artifacts"][b].as_str().unwrap(),
            sha(&a.join("bin").join(b)),
            "{b}"
        );
    }
    assert_eq!(
        prov["sbom_sha256"].as_str().unwrap(),
        sha(&a.join("SBOM.cdx.json"))
    );
    let lock_sha = sha(&Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.lock"));
    assert_eq!(
        prov["source"]["cargo_lock_sha256"].as_str().unwrap(),
        lock_sha
    );
    assert!(
        prov["toolchain"]["rustc"]
            .as_str()
            .unwrap()
            .starts_with("rustc")
    );
    // Notices carry real license text, and the SBOM is reproducible from the same lock file.
    let notices = std::fs::read_to_string(a.join("THIRD_PARTY_NOTICES.txt")).unwrap();
    assert!(notices.contains("Permission is hereby granted") && notices.contains("Apache License"));
    let again = work.join("again");
    let o = Command::new("python3")
        .arg(scripts().join("supply-chain.py"))
        .args(["--out", again.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        std::fs::read(again.join("SBOM.cdx.json")).unwrap(),
        std::fs::read(a.join("SBOM.cdx.json")).unwrap()
    );
    assert_eq!(
        std::fs::read(again.join("THIRD_PARTY_NOTICES.txt")).unwrap(),
        std::fs::read(a.join("THIRD_PARTY_NOTICES.txt")).unwrap()
    );
}

// ------------------------------------------------------------------ SEC-016 (native)

#[test]
fn native_packages_carry_the_same_versioned_files_and_links() {
    let work = tmp("native");
    let a = archive(&work, "9.6.0");
    let outd = work.join("pkgs");
    let (c, o) = sh(
        scripts().join("native-package.sh").to_str().unwrap(),
        &[
            "--archive-dir",
            a.to_str().unwrap(),
            "--out",
            outd.to_str().unwrap(),
        ],
        &work,
    );
    assert_eq!(c, 0, "{o}");
    // .deb: an ar archive of debian-binary, control and data; control names the version.
    let deb = std::fs::read_dir(&outd)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "deb"))
        .expect("a deb is always built");
    let members = String::from_utf8_lossy(
        &Command::new("ar")
            .arg("t")
            .arg(&deb)
            .output()
            .unwrap()
            .stdout,
    )
    .to_string();
    assert_eq!(
        members.split_whitespace().collect::<Vec<_>>(),
        ["debian-binary", "control.tar.gz", "data.tar.gz"]
    );
    let x = work.join("deb-x");
    std::fs::create_dir_all(&x).unwrap();
    assert!(
        Command::new("ar")
            .arg("x")
            .arg(&deb)
            .current_dir(&x)
            .status()
            .unwrap()
            .success()
    );
    let control = Command::new("tar")
        .args(["-xzOf", "control.tar.gz", "./control"])
        .current_dir(&x)
        .output()
        .unwrap();
    let control = String::from_utf8_lossy(&control.stdout).to_string();
    assert!(
        control.contains("Package: seyal-core") && control.contains("Version: 9.6.0"),
        "{control}"
    );
    let data = String::from_utf8_lossy(
        &Command::new("tar")
            .args(["-tzvf", "data.tar.gz"])
            .current_dir(&x)
            .output()
            .unwrap()
            .stdout,
    )
    .to_string();
    assert!(
        data.contains("usr/lib/seyal-core/9.6.0/bin/seyald")
            && data.contains("usr/lib/seyal-core/9.6.0/SBOM.cdx.json"),
        "{data}"
    );
    assert!(
        data.contains("usr/bin/seyalctl -> /usr/lib/seyal-core/9.6.0/bin/seyalctl"),
        "{data}"
    );
    assert!(data.contains("uninstall.sh"), "{data}");
    // .pkg on macOS: pkgbuild is the vendor's own tool; the payload lists the same files.
    if cfg!(target_os = "macos") {
        let pkg = outd.join("seyal-core-9.6.0.pkg");
        assert!(pkg.exists());
        let l = Command::new("pkgutil")
            .arg("--payload-files")
            .arg(&pkg)
            .output()
            .unwrap();
        let l = String::from_utf8_lossy(&l.stdout).to_string();
        assert!(
            l.contains("lib/seyal-core/9.6.0/bin/seyald") && l.contains("bin/seyal-mcp"),
            "{l}"
        );
    }
}

#[test]
fn the_deb_installs_and_removes_with_the_real_package_manager() {
    let have = |args: &[&str]| {
        Command::new("docker")
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if !have(&["image", "inspect", "rust:latest"]) {
        common::skipped("docker or the rust:latest image (Debian) is not available");
        return;
    }
    let work = common::unique_dir("deb");
    let a = archive(&work, "9.7.0");
    let outd = work.join("pkgs");
    let (c, o) = sh(
        scripts().join("native-package.sh").to_str().unwrap(),
        &[
            "--archive-dir",
            a.to_str().unwrap(),
            "--out",
            outd.to_str().unwrap(),
            "--kind",
            "deb",
        ],
        &work,
    );
    assert_eq!(c, 0, "{o}");
    let script = "set -e; dpkg -i /pkgs/*.deb >/dev/null; dpkg -s seyal-core | grep -q '^Version: 9.7.0'; \
                  test -L /usr/bin/seyalctl; test -f /usr/lib/seyal-core/9.7.0/SBOM.cdx.json; \
                  dpkg -L seyal-core | grep -q uninstall.sh; dpkg -r seyal-core >/dev/null; \
                  test ! -e /usr/lib/seyal-core; test ! -e /usr/bin/seyalctl; echo DEB-OK";
    let r = Command::new("docker")
        .args([
            "run",
            "--rm",
            "-v",
            &format!("{}:/pkgs:ro", outd.display()),
            "rust:latest",
            "sh",
            "-c",
            script,
        ])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&r.stdout).to_string() + &String::from_utf8_lossy(&r.stderr);
    // The package is for the architecture of the machine that built it; a different container
    // architecture (an emulated one) is a skip, not a failure.
    if text.contains("architecture") && !text.contains("DEB-OK") {
        common::skipped(&format!("container architecture differs: {text}"));
        return;
    }
    assert!(text.contains("DEB-OK"), "{text}");
    let _ = common::remove_own(&work);
}
