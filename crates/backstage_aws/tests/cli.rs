//! The wire contract, exercised through the real binary without AWS: one JSON
//! document on stdout, and the documented exit code for each kind of outcome.
use serde_json::Value;
use std::{error::Error, path::Path, process::Command};

const BINARY: &str = env!("CARGO_BIN_EXE_backstage-aws");
const FAKE_TERRAFORM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/terraform");
const SETTINGS: [&str; 7] = [
    "--name=portal",
    "--aws-account-id=123456789012",
    "--aws-region=us-east-1",
    "--domain-name=preview.example.com",
    "--route53-zone-id=Z123456789ABC",
    "--github-repository=example/portal",
    "--owner-github-id=123456",
];

type TestResult = Result<(), Box<dyn Error>>;

struct Outcome {
    exit: Option<i32>,
    ok: Option<bool>,
    command: Option<String>,
    code: Option<String>,
    result: Value,
}

/// Runs the binary with a clean environment. Parsing fails unless stdout is
/// exactly one JSON document.
fn run(args: &[&str]) -> Result<Outcome, Box<dyn Error>> {
    let output = Command::new(BINARY).args(args).env_clear().output()?;
    let document: Value = serde_json::from_slice(&output.stdout)?;
    let text = |pointer: &str| {
        document
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    Ok(Outcome {
        exit: output.status.code(),
        ok: document.get("ok").and_then(Value::as_bool),
        command: text("/command"),
        code: text("/error/code"),
        result: document
            .get("result")
            .map_or(Value::Null, std::clone::Clone::clone),
    })
}

/// A directory holding a Terraform stand-in that reports `version`.
fn terraform(version: &str) -> Result<(tempfile::TempDir, String), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let link = dir.path().join(format!("terraform-{version}"));
    std::os::unix::fs::symlink(FAKE_TERRAFORM, &link)?;
    let flag = format!("--terraform={}", link.display());
    Ok((dir, flag))
}

fn failure(outcome: &Outcome) -> (Option<i32>, Option<bool>, Option<&str>) {
    (outcome.exit, outcome.ok, outcome.code.as_deref())
}

#[test]
fn bad_input_exits_2_with_a_json_error() -> TestResult {
    let unknown = run(&["frobnicate"])?;
    assert_eq!(
        failure(&unknown),
        (Some(2), Some(false), Some("INVALID_INPUT"))
    );
    assert_eq!(unknown.command.as_deref(), Some("unknown"));

    let missing_settings = run(&["env", "status"])?;
    assert_eq!(
        failure(&missing_settings),
        (Some(2), Some(false), Some("INVALID_INPUT"))
    );
    assert_eq!(missing_settings.command.as_deref(), Some("env status"));

    let mut reserved = SETTINGS.to_vec();
    reserved.extend(["--namespace=postgres", "env", "up", "--approve"]);
    assert_eq!(
        failure(&run(&reserved)?),
        (Some(2), Some(false), Some("INVALID_INPUT"))
    );
    Ok(())
}

#[test]
fn every_remote_mutation_without_approval_makes_no_changes() -> TestResult {
    let (_dir, terraform) = terraform("1.17.2")?;
    let scratch = tempfile::tempdir()?;
    let project_flag = format!("--project={}", scratch.path().display());
    let dump = scratch.path().join("dump");
    let dump_file = format!("--file={}", dump.display());
    let mutations: [&[&str]; 11] = [
        &["bootstrap"],
        &["base"],
        &["seed", "--file=/nonexistent"],
        &["build"],
        &["env", "up"],
        &["env", "down"],
        &["secrets", "set-identity"],
        &["db", "rotate-password"],
        &["db", "dump", dump_file.as_str()],
        &["publish"],
        &["up"],
    ];
    for mutation in mutations {
        let mut args = SETTINGS.to_vec();
        args.push(&terraform);
        args.push(&project_flag);
        args.extend(mutation);
        let refused = run(&args)?;
        assert_eq!(
            failure(&refused),
            (Some(3), Some(false), Some("APPROVAL_REQUIRED")),
            "{mutation:?}"
        );
        assert!(!dump.exists(), "{mutation:?}");
        assert_eq!(
            std::fs::read_dir(scratch.path())?.count(),
            0,
            "{mutation:?}"
        );
    }
    Ok(())
}

#[test]
fn deployment_settings_are_read_from_the_environment_without_flags() -> TestResult {
    let (_dir, terraform_flag) = terraform("1.17.2")?;
    let terraform_path = terraform_flag
        .strip_prefix("--terraform=")
        .ok_or("terraform fixture flag")?;
    let output = Command::new(BINARY)
        .args(["env", "up"])
        .env_clear()
        .envs([
            ("BACKSTAGE_AWS_NAME", "portal"),
            ("BACKSTAGE_AWS_AWS_ACCOUNT_ID", "123456789012"),
            ("BACKSTAGE_AWS_AWS_REGION", "us-east-1"),
            ("BACKSTAGE_AWS_DOMAIN_NAME", "preview.example.com"),
            ("BACKSTAGE_AWS_ROUTE53_ZONE_ID", "Z123456789ABC"),
            ("BACKSTAGE_AWS_GITHUB_REPOSITORY", "example/portal"),
            ("BACKSTAGE_AWS_OWNER_GITHUB_ID", "123456"),
            ("BACKSTAGE_AWS_NAMESPACE", "from-env"),
            ("BACKSTAGE_AWS_TERRAFORM", terraform_path),
        ])
        .output()?;
    let document: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(document.get("ok"), Some(&Value::from(false)));
    assert_eq!(
        document.pointer("/error/code"),
        Some(&Value::from("APPROVAL_REQUIRED"))
    );
    assert_eq!(document.get("command"), Some(&Value::from("env up")));
    Ok(())
}

#[test]
fn any_other_terraform_version_is_a_failed_precondition() -> TestResult {
    let (_dir, terraform) = terraform("1.9.0")?;
    let mut args = SETTINGS.to_vec();
    args.extend([terraform.as_str(), "env", "up", "--approve"]);
    assert_eq!(
        failure(&run(&args)?),
        (Some(3), Some(false), Some("PRECONDITION_FAILED"))
    );
    Ok(())
}

#[test]
fn check_needs_no_settings_and_init_writes_a_project_once() -> TestResult {
    let (_dir, terraform) = terraform("1.17.2")?;
    let scratch = tempfile::tempdir()?;
    let project = scratch.path().join("project");
    let output = format!("--output={}", project.display());

    let mut init = SETTINGS.to_vec();
    init.extend(["init", output.as_str()]);
    let created = run(&init)?;
    assert_eq!((created.exit, created.ok), (Some(0), Some(true)));
    assert!(created.result.get("files").and_then(Value::as_u64) > Some(50));
    assert!(Path::new(&project).join("infra/env/main.tf").is_file());
    assert_eq!(
        failure(&run(&init)?),
        (Some(2), Some(false), Some("INVALID_INPUT"))
    );

    let project_flag = format!("--project={}", project.display());
    let checked = run(&["check", project_flag.as_str(), terraform.as_str()])?;
    assert_eq!((checked.exit, checked.ok), (Some(0), Some(true)));
    assert_eq!(
        checked.result.pointer("/passed/15"),
        Some(&Value::from("env.test"))
    );

    let elsewhere = format!("--project={}", scratch.path().display());
    let not_a_project = run(&["check", elsewhere.as_str(), terraform.as_str()])?;
    assert_eq!(
        failure(&not_a_project),
        (Some(3), Some(false), Some("PRECONDITION_FAILED"))
    );
    Ok(())
}

#[test]
fn verify_postgres_bin_requires_runtime() -> TestResult {
    let refused = run(&["verify", "--postgres-bin=/tmp/postgres"])?;
    assert_eq!(
        failure(&refused),
        (Some(2), Some(false), Some("INVALID_INPUT"))
    );
    Ok(())
}

#[test]
fn verify_reports_offline_checks_without_applying() -> TestResult {
    let root = tempfile::tempdir()?;
    let bin = root.path().join("bin");
    std::fs::create_dir(&bin)?;
    std::fs::write(bin.join("cargo"), "#!/bin/sh\nexit 0\n")?;
    std::fs::set_permissions(
        bin.join("cargo"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )?;
    let terraform = bin.join("terraform-1.17.2");
    std::os::unix::fs::symlink(FAKE_TERRAFORM, &terraform)?;
    let source = root.path().join("source");
    std::fs::create_dir_all(source.join("template/infra/access"))?;
    std::fs::create_dir_all(source.join("crates/backstage_aws"))?;
    std::fs::write(source.join("Cargo.toml"), "[workspace]\n")?;
    std::fs::write(source.join("rust-toolchain.toml"), "[toolchain]\n")?;
    let project = root.path().join("project");
    for stack in ["access", "bootstrap", "base", "env"] {
        std::fs::create_dir_all(project.join("infra").join(stack))?;
    }
    let report = root.path().join("verify-report.html");
    let output = Command::new(BINARY)
        .args([
            format!("--project={}", project.display()),
            format!("--terraform={}", terraform.display()),
            "verify".to_owned(),
            format!("--source={}", source.display()),
            format!("--report={}", report.display()),
            "--plan".to_owned(),
        ])
        .env_clear()
        .env("PATH", &bin)
        .output()?;
    let document: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(document.get("ok"), Some(&Value::from(true)));
    assert_eq!(document.get("command"), Some(&Value::from("verify")));
    assert_eq!(
        document.pointer("/result/aws_sdk_called"),
        Some(&Value::from(false))
    );
    assert_eq!(
        document.pointer("/result/terraform_apply"),
        Some(&Value::from("not_run"))
    );
    assert_eq!(
        document.pointer("/result/plan_invoked"),
        Some(&Value::from(true))
    );
    assert_eq!(
        document.pointer("/result/status"),
        Some(&Value::from("local_checks_passed"))
    );
    let verified = document
        .pointer("/result/verified_locally")
        .and_then(Value::as_array)
        .ok_or("verified_locally is missing")?;
    assert!(verified.iter().all(|check| {
        matches!(
            check.get("status").and_then(Value::as_str),
            Some("passed" | "failed")
        )
    }));
    let unchecked = document
        .pointer("/result/not_verified")
        .and_then(Value::as_array)
        .ok_or("not_verified is missing")?;
    assert!(unchecked.iter().any(|check| {
        check.get("id").and_then(Value::as_str) == Some("release.archive")
            && check.get("status").and_then(Value::as_str) == Some("not_checked")
            && check
                .get("detail")
                .and_then(Value::as_str)
                .is_some_and(|detail| detail.contains("release-archive limit"))
    }));
    for id in [
        "aws_account",
        "release_v0_1_0",
        "terraform_apply",
        "up_approve",
    ] {
        assert!(
            unchecked.iter().any(|check| {
                check.get("id").and_then(Value::as_str) == Some(id)
                    && check.get("status").and_then(Value::as_str) == Some("not_checked")
            }),
            "{id}"
        );
    }
    let calls = std::fs::read_to_string(project.join("calls.log"))?;
    assert!(calls.lines().all(|line| !line.contains("apply")));
    assert!(calls.contains("plan -input=false -lock=false -refresh=false -no-color"));
    let html = std::fs::read_to_string(&report)?;
    assert!(html.contains("Verified locally"));
    assert!(html.contains("Not verified"));
    assert!(html.contains("v0.1.0"));
    Ok(())
}
