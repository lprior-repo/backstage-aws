//! The project template, embedded in the binary and written out by `init`.
use crate::{
    error::{Error, Result},
    settings::ValidatedSettings,
    terraform::generate,
};
use include_dir::{Dir, DirEntry, include_dir};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt::Write as _, fs, path::Path};

// `build.rs` stages the copy of `template/` that the template's own ignore
// rules keep; embedding the source directory would ship local build output.
static TEMPLATE: Dir<'_> = include_dir!("$OUT_DIR/template");
const MARKER: &str = "__BACKSTAGE_AWS_";
const MANIFEST_PATH: &str = ".backstage-aws/manifest.json";
const TEMPLATE_SCHEMA_VERSION: u32 = 1;

#[derive(Serialize)]
pub(crate) struct InitResult {
    output: String,
    files: usize,
    settings_file: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct TemplateManifest {
    cli_version: String,
    template_schema_version: u32,
    files: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub(crate) struct UpgradeResult {
    applied: bool,
    from_cli_version: String,
    to_cli_version: String,
    up_to_date: Vec<String>,
    updatable: Vec<String>,
    updated: Vec<String>,
    conflicts: Vec<String>,
}

/// Records the environment's settings in the project, where CI and operators
/// load them from. Returns the path relative to the project.
pub(crate) fn write_settings_file(settings: &ValidatedSettings, project: &Path) -> Result<String> {
    let failed = |error: std::io::Error| Error::state_failed(error.to_string());
    let relative = format!("environments/{}.env", settings.settings.environment);
    fs::create_dir_all(project.join("environments")).map_err(failed)?;
    fs::write(project.join(&relative), settings.settings_file()).map_err(failed)?;
    Ok(relative)
}

fn is_managed_path(relative: &str) -> bool {
    relative.starts_with("infra/") || relative.starts_with(".github/")
}

fn render_template_file(settings: &ValidatedSettings, path: &Path, raw: &[u8]) -> Result<Vec<u8>> {
    if matches!(
        path.extension().and_then(std::ffi::OsStr::to_str),
        Some("tf" | "hcl")
    ) {
        generate::blueprint(path, raw)
    } else {
        render_contents(settings, raw)
    }
}

fn write_manifest(project: &Path, files: BTreeMap<String, String>) -> Result<()> {
    let failed = |error: std::io::Error| Error::state_failed(error.to_string());
    let manifest_file = project.join(MANIFEST_PATH);
    if let Some(parent) = manifest_file.parent() {
        fs::create_dir_all(parent).map_err(failed)?;
    }
    let manifest = TemplateManifest {
        cli_version: String::from(env!("CARGO_PKG_VERSION")),
        template_schema_version: TEMPLATE_SCHEMA_VERSION,
        files,
    };
    let mut json = serde_json::to_string_pretty(&manifest)
        .map_err(|error| Error::state_failed(error.to_string()))?;
    json.push('\n');
    fs::write(manifest_file, json).map_err(failed)
}

/// Writes the template into a new directory, substituting project values.
pub(crate) fn render_template(settings: &ValidatedSettings, output: &Path) -> Result<InitResult> {
    let failed = |error: std::io::Error| Error::state_failed(error.to_string());
    if let Some(parent) = output.parent().filter(|path| !path.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(failed)?;
    }
    // Claim the destination atomically; an existence check followed by
    // create_dir_all could let concurrent init calls overwrite each other.
    fs::create_dir(output).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            Error::invalid_input(format!(
                "{} already exists; `init` only writes to a new directory",
                output.display()
            ))
        } else {
            failed(error)
        }
    })?;
    let mut files = 0_usize;
    let mut managed_hashes = BTreeMap::new();
    let mut pending = vec![&TEMPLATE];
    while let Some(directory) = pending.pop() {
        fs::create_dir_all(output.join(directory.path())).map_err(failed)?;
        for entry in directory.entries() {
            match entry {
                DirEntry::Dir(child) => pending.push(child),
                DirEntry::File(file) => {
                    let path = file.path();
                    let contents = render_template_file(settings, path, file.contents())?;
                    if let Some(rel) = path.to_str()
                        && is_managed_path(rel)
                    {
                        managed_hashes.insert(rel.to_owned(), sha256_hex(&contents));
                    }
                    fs::write(output.join(path), contents).map_err(failed)?;
                    files = files.saturating_add(1);
                }
            }
        }
    }
    write_manifest(output, managed_hashes)?;
    files = files.saturating_add(1);
    Ok(InitResult {
        output: output.display().to_string(),
        settings_file: write_settings_file(settings, output)?,
        files: files.saturating_add(1),
    })
}

/// Compares CLI-managed files (`infra/` and `.github/`) against the embedded
/// template recorded in `.backstage-aws/manifest.json`. When `apply` is true,
/// unmodified managed files are updated in place and conflicts are preserved.
pub(crate) fn upgrade(
    settings: &ValidatedSettings,
    project: &Path,
    apply: bool,
) -> Result<UpgradeResult> {
    let failed = |error: std::io::Error| Error::state_failed(error.to_string());
    let manifest_file = project.join(MANIFEST_PATH);
    let raw_manifest = fs::read_to_string(&manifest_file).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::precondition_failed(format!(
                "{} not found; initialize the project with a manifest-aware CLI before running `upgrade`",
                manifest_file.display()
            ))
        } else {
            failed(error)
        }
    })?;
    let mut manifest: TemplateManifest = serde_json::from_str(&raw_manifest).map_err(|error| {
        Error::invalid_input(format!("invalid {}: {error}", manifest_file.display()))
    })?;
    let from_cli_version = manifest.cli_version.clone();

    let mut embedded = BTreeMap::new();
    let mut pending = vec![&TEMPLATE];
    while let Some(directory) = pending.pop() {
        for entry in directory.entries() {
            match entry {
                DirEntry::Dir(child) => pending.push(child),
                DirEntry::File(file) => {
                    let path = file.path();
                    if let Some(rel) = path.to_str()
                        && is_managed_path(rel)
                    {
                        let rendered = render_template_file(settings, path, file.contents())?;
                        embedded.insert(rel.to_owned(), rendered);
                    }
                }
            }
        }
    }

    let mut up_to_date = Vec::new();
    let mut updatable = Vec::new();
    let mut updated = Vec::new();
    let mut conflicts = Vec::new();

    for (rel, new_bytes) in embedded {
        let new_hash = sha256_hex(&new_bytes);
        let disk_path = project.join(&rel);
        let disk_hash = match fs::read(&disk_path) {
            Ok(bytes) => Some(sha256_hex(&bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(failed(error)),
        };
        if disk_hash.as_deref() == Some(new_hash.as_str()) {
            up_to_date.push(rel.clone());
            manifest.files.insert(rel, new_hash);
            continue;
        }
        let recorded = manifest.files.get(&rel).map(String::as_str);
        let clean_to_update = match (disk_hash.as_deref(), recorded) {
            (None, _) => true,
            (Some(current), Some(expected)) => current == expected,
            (Some(_), None) => false,
        };
        if clean_to_update {
            updatable.push(rel.clone());
            if apply {
                if let Some(parent) = disk_path.parent() {
                    fs::create_dir_all(parent).map_err(failed)?;
                }
                fs::write(&disk_path, &new_bytes).map_err(failed)?;
                manifest.files.insert(rel.clone(), new_hash);
                updated.push(rel);
            }
        } else {
            conflicts.push(rel);
        }
    }

    if apply {
        write_manifest(project, manifest.files)?;
    }

    Ok(UpgradeResult {
        applied: apply,
        from_cli_version,
        to_cli_version: String::from(env!("CARGO_PKG_VERSION")),
        up_to_date,
        updatable,
        updated,
        conflicts,
    })
}

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// Pure-Rust SHA-256 hex digest using only `std` (no extra crate dependencies).
fn sha256_hex(data: &[u8]) -> String {
    let mut state: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    let bit_len = u64::try_from(data.len())
        .unwrap_or(u64::MAX)
        .wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len().saturating_add(72));
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len().rem_euclid(64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (blocks, _) = padded.as_chunks::<64>();
    for block in blocks {
        let mut schedule = [0_u32; 64];
        let (words, _) = block.as_chunks::<4>();
        for (slot, chunk) in schedule.iter_mut().zip(words) {
            *slot = u32::from_be_bytes(*chunk);
        }
        for idx in 16_usize..64 {
            let w15 = schedule.get(idx.saturating_sub(15)).copied().unwrap_or(0);
            let w2 = schedule.get(idx.saturating_sub(2)).copied().unwrap_or(0);
            let w16 = schedule.get(idx.saturating_sub(16)).copied().unwrap_or(0);
            let w7 = schedule.get(idx.saturating_sub(7)).copied().unwrap_or(0);
            let s0 = w15.rotate_right(7) ^ w15.rotate_right(18) ^ (w15 >> 3);
            let s1 = w2.rotate_right(17) ^ w2.rotate_right(19) ^ (w2 >> 10);
            if let Some(slot) = schedule.get_mut(idx) {
                *slot = w16.wrapping_add(s0).wrapping_add(w7).wrapping_add(s1);
            }
        }
        let [
            mut r0,
            mut r1,
            mut r2,
            mut r3,
            mut r4,
            mut r5,
            mut r6,
            mut r7,
        ] = state;
        for (round_k, word) in SHA256_K.into_iter().zip(schedule) {
            let s1 = r4.rotate_right(6) ^ r4.rotate_right(11) ^ r4.rotate_right(25);
            let ch = (r4 & r5) ^ ((!r4) & r6);
            let temp1 = r7
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(round_k)
                .wrapping_add(word);
            let s0 = r0.rotate_right(2) ^ r0.rotate_right(13) ^ r0.rotate_right(22);
            let maj = (r0 & r1) ^ (r0 & r2) ^ (r1 & r2);
            let temp2 = s0.wrapping_add(maj);

            r7 = r6;
            r6 = r5;
            r5 = r4;
            r4 = r3.wrapping_add(temp1);
            r3 = r2;
            r2 = r1;
            r1 = r0;
            r0 = temp1.wrapping_add(temp2);
        }
        let delta = [r0, r1, r2, r3, r4, r5, r6, r7];
        for (slot, add) in state.iter_mut().zip(delta) {
            *slot = slot.wrapping_add(add);
        }
    }
    let mut hex = String::with_capacity(64);
    for word in state {
        let _ = write!(hex, "{word:08x}");
    }
    hex
}

/// Text files get their placeholders replaced; binary files pass through.
fn render_contents(settings: &ValidatedSettings, contents: &[u8]) -> Result<Vec<u8>> {
    let Ok(text) = std::str::from_utf8(contents) else {
        return Ok(contents.to_vec());
    };
    let rendered = text
        .replace("__BACKSTAGE_AWS_NAME__", &settings.settings.name)
        .replace(
            "__BACKSTAGE_AWS_OWNER_ID__",
            &settings.owner_github_id.0.to_string(),
        )
        .replace("__BACKSTAGE_AWS_CLI_VERSION__", env!("CARGO_PKG_VERSION"))
        .replace(
            "__BACKSTAGE_AWS_REPOSITORY__",
            &settings.settings.github_repository,
        )
        .replace(
            "__BACKSTAGE_AWS_CLI_REPOSITORY__",
            "lprior-repo/backstage-aws",
        );
    if rendered.contains(MARKER) {
        return Err(Error::state_failed(
            "the embedded template contains an unknown placeholder",
        ));
    }
    Ok(rendered.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use std::path::PathBuf;

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    fn files_under(root: &Path) -> std::io::Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(directory)? {
                let path = entry?.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        Ok(files)
    }

    #[test]
    fn sha256_matches_standard_test_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// The 55→56 boundary is where the length field no longer fits in the
    /// first block, flipping SHA-256 from one-block to two-block padding.
    #[test]
    fn sha256_matches_the_block_boundary_vectors() {
        let fifty_two = "abcdefghijklmnopqrstuvwxyz".repeat(2);
        let at_55 = format!("{fifty_two}abc");
        let at_56 = format!("{fifty_two}abcd");
        let at_64 = format!("{fifty_two}abcdefghijkl");
        assert_eq!(at_55.len(), 55);
        assert_eq!(at_56.len(), 56);
        assert_eq!(at_64.len(), 64);
        assert_eq!(
            sha256_hex(at_55.as_bytes()),
            "595615dbe4f0f407ae397d08b4c2cb870cb9b0e11937416f950c5160acf9c005"
        );
        assert_eq!(
            sha256_hex(at_56.as_bytes()),
            "784f623b787495078e93ff28a25b581df0584055a7e71d8cd90c454716b92f51"
        );
        assert_eq!(
            sha256_hex(at_64.as_bytes()),
            "2fcd5a0d60e4c941381fcc4e00a4bf8be422c3ddfafb93c809e8d1e2bfffae8e"
        );
    }

    #[test]
    fn init_writes_the_project_with_every_placeholder_resolved() -> TestResult {
        let temp = tempfile::tempdir()?;
        let output = temp.path().join("generated");
        let settings = Settings::sample(output.clone()).validate()?;
        let result = render_template(&settings, &output)?;
        let written = files_under(&output)?;
        assert_eq!(written.len(), result.files);
        for path in &written {
            let bytes = fs::read(path)?;
            let unresolved = bytes
                .windows(MARKER.len())
                .any(|window| window == MARKER.as_bytes());
            assert!(!unresolved, "{}", path.display());
            // Working files left in the template directory would be embedded.
            let name = path.to_string_lossy();
            let stray = [
                ".terraform/",
                ".tfstate",
                ".tfvars.json",
                ".tfplan",
                "node_modules/",
            ];
            assert!(!stray.iter().any(|part| name.contains(part)), "{name}");
        }
        let catalog = fs::read_to_string(output.join("app/app-config.yaml"))?;
        assert!(catalog.contains("portal"));
        for required in [
            ".gitignore",
            ".github/workflows/preview.yml",
            ".backstage-aws/manifest.json",
            "infra/env/.terraform.lock.hcl",
            "app/yarn.lock",
        ] {
            assert!(output.join(required).is_file(), "{required}");
        }
        let check = upgrade(&settings, &output, false)?;
        assert!(check.updatable.is_empty(), "{:?}", check.updatable);
        assert!(check.conflicts.is_empty(), "{:?}", check.conflicts);
        Ok(())
    }

    #[test]
    fn init_never_writes_into_an_existing_directory() -> TestResult {
        let temp = tempfile::tempdir()?;
        let settings = Settings::sample(temp.path().to_path_buf()).validate()?;
        let refused = render_template(&settings, temp.path()).map_err(|error| error.code());
        assert_eq!(refused.err(), Some("INVALID_INPUT"));
        assert_eq!(files_under(temp.path())?.len(), 0);
        Ok(())
    }

    #[test]
    fn local_example_registers_catalog_from_disk_without_github() -> TestResult {
        let temp = tempfile::tempdir()?;
        let output = temp.path().join("generated");
        let settings = Settings::sample(output.clone()).validate()?;
        render_template(&settings, &output)?;
        let example = fs::read_to_string(output.join("app/app-config.local.example.yaml"))?;
        assert!(
            example.contains("target: ../../catalog/entities.yaml"),
            "{example}"
        );
        assert!(
            example.contains("target: ../../catalog/org.yaml"),
            "{example}"
        );
        assert!(!example.contains("https://github.com/"), "{example}");
        assert!(!example.contains("GITHUB_TOKEN"), "{example}");
        let base = fs::read_to_string(output.join("app/app-config.yaml"))?;
        assert!(
            !base.trim_end().ends_with("- type: file"),
            "a catalog location without a target must not be generated"
        );
        Ok(())
    }

    #[test]
    fn init_refuses_a_dangling_symlink_without_creating_its_target() -> TestResult {
        let temp = tempfile::tempdir()?;
        let output = temp.path().join("project");
        let target = temp.path().join("missing-target");
        std::os::unix::fs::symlink(&target, &output)?;
        let settings = Settings::sample(output.clone()).validate()?;
        let refused = render_template(&settings, &output);
        assert_eq!(
            refused.map_err(|error| error.code()).err(),
            Some("INVALID_INPUT")
        );
        assert_eq!(fs::read_link(&output)?, target);
        assert!(!target.exists());
        Ok(())
    }

    #[test]
    fn an_unknown_placeholder_is_an_error_not_silent_output() -> TestResult {
        let settings = Settings::sample(PathBuf::from(".")).validate()?;
        let unknown = render_contents(&settings, b"name: __BACKSTAGE_AWS_UNKNOWN__");
        assert!(unknown.is_err());
        let binary = render_contents(&settings, &[0xff, 0xfe, 0x00])?;
        assert_eq!(binary, vec![0xff, 0xfe, 0x00]);
        Ok(())
    }
}
