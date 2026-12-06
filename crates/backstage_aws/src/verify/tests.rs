use super::{CheckStatus, Options, PLAN_ARGS, ReportStatus, RuntimeMode, execute, html};
use crate::container::ContainerEngine;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const FAKE_TERRAFORM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/terraform");

type TestResult<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn script(path: &Path, body: &str) -> TestResult {
    fs::write(path, body)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

fn source_checkout(path: &Path) -> TestResult {
    fs::write(path.join("Cargo.toml"), "[workspace]\nmembers = []\n")?;
    fs::write(
        path.join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.99.1\"\n",
    )?;
    fs::create_dir_all(path.join("template/infra/access"))?;
    fs::create_dir_all(path.join("crates/backstage_aws"))?;
    Ok(())
}

fn generated_project(path: &Path) -> TestResult {
    for stack in ["access", "bootstrap", "base", "env"] {
        fs::create_dir_all(path.join("infra").join(stack))?;
    }
    Ok(())
}

fn terraform_link(dir: &Path) -> TestResult<PathBuf> {
    let link = dir.join("terraform-1.17.2");
    std::os::unix::fs::symlink(FAKE_TERRAFORM, &link)?;
    Ok(link)
}

fn options(
    root: &Path,
    project: &Path,
    cargo: &Path,
    terraform: &Path,
    plan: bool,
    runtime: bool,
) -> Options {
    Options {
        project: project.to_path_buf(),
        invocation_dir: root.to_path_buf(),
        source: None,
        terraform: terraform.to_path_buf(),
        cargo: cargo.to_path_buf(),
        corepack: PathBuf::from("corepack"),
        report_path: root.join("verify-report.html"),
        runtime: if runtime {
            RuntimeMode::Explicit
        } else {
            RuntimeMode::Off
        },
        postgres_bin: None,
        plan,
        container_engine: ContainerEngine::Docker,
    }
}

fn status_of<'a>(report: &'a super::Report, id: &str) -> Option<&'a super::Check> {
    report
        .verified_locally
        .iter()
        .chain(report.not_verified.iter())
        .find(|check| check.id == id)
}

#[tokio::test]
async fn a_release_sized_executable_is_smoke_checked_and_an_oversized_one_is_not() -> TestResult {
    let root = tempfile::tempdir()?;
    let program = root.path().join("stand-in");
    fs::write(
        &program,
        "#!/bin/sh\ncase \"$1\" in\n  --version) printf '%s\\n' 'backstage-aws 0.1.0';;\n  --help) printf '%s\\n' 'Usage: backstage-aws';;\n  *) printf '%s\\n' '{\"ok\":false,\"command\":\"unknown\",\"error\":{\"code\":\"INVALID_INPUT\",\"message\":\"no\",\"retryable\":false}}'; exit 2;;\nesac\n",
    )?;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755))?;
    let mut verified = Vec::new();
    let mut skipped = Vec::new();
    super::record_release_smoke(&program, &mut verified, &mut skipped).await?;
    assert!(skipped.is_empty());
    assert!(verified.iter().all(|check| {
        check.status == CheckStatus::Passed && check.detail.contains("attestation was not verified")
    }));
    assert_eq!(
        verified
            .iter()
            .map(|check| check.id.as_str())
            .collect::<Vec<_>>(),
        [
            "release-archive.version",
            "release-archive.help",
            "release-archive.invalid-command",
        ]
    );

    let oversized = root.path().join("huge");
    let file = fs::File::create(&oversized)?;
    file.set_len(crate::release_check::MAX_BINARY_BYTES.saturating_add(1))?;
    drop(file);
    let mut verified = Vec::new();
    let mut skipped = Vec::new();
    super::record_release_smoke(&oversized, &mut verified, &mut skipped).await?;
    assert!(verified.is_empty());
    let skipped = skipped.first().ok_or("missing oversized result")?;
    assert_eq!(skipped.status, CheckStatus::NotChecked);
    assert!(skipped.detail.contains("release-archive limit"));
    Ok(())
}

#[test]
fn plan_arguments_do_not_apply_or_write_a_plan_file() {
    assert_eq!(PLAN_ARGS.first().copied(), Some("plan"));
    assert!(
        PLAN_ARGS
            .iter()
            .all(|arg| { *arg != "apply" && !arg.contains("apply") && !arg.contains("-out") })
    );
}

#[test]
fn the_html_report_escapes_check_text_and_names_both_groups() -> TestResult {
    let report = super::Report {
        status: ReportStatus::LocalChecksPassed,
        summary: "Every local check that ran passed.".to_owned(),
        aws_sdk_called: false,
        terraform_apply: "not_run",
        plan_invoked: false,
        html_path: "verify-report.html".to_owned(),
        verified_locally: vec![super::Check {
            id: "cargo.fmt".to_owned(),
            status: CheckStatus::Passed,
            detail: "<script>alert(1)</script>".to_owned(),
        }],
        not_verified: vec![super::Check {
            id: "aws_account".to_owned(),
            status: CheckStatus::NotChecked,
            detail: "No AWS API was called.".to_owned(),
        }],
    };
    let html = html::render(&report);
    assert!(html.contains("Verified locally"));
    assert!(html.contains("Not verified"));
    assert!(html.contains("The AWS SDK was not called"));
    assert!(html.contains("terraform apply was not run"));
    assert!(!html.contains("<script>alert(1)</script>"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("Not checked"));
    Ok(())
}

#[tokio::test]
async fn a_generated_project_reports_local_passes_and_live_gaps() -> TestResult {
    let root = tempfile::tempdir()?;
    let project = root.path().join("project");
    generated_project(&project)?;
    let log = root.path().join("cargo.log");
    let cargo = root.path().join("cargo");
    script(
        &cargo,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 0\n",
            log.display()
        ),
    )?;
    let terraform = terraform_link(root.path())?;
    let source = root.path().join("source");
    fs::create_dir(&source)?;
    source_checkout(&source)?;
    let mut options = options(root.path(), &project, &cargo, &terraform, false, false);
    options.source = Some(source);
    let report = execute(&options).await?;
    assert_eq!(report.status, ReportStatus::LocalChecksPassed);
    assert!(!report.aws_sdk_called);
    assert_eq!(report.terraform_apply, "not_run");
    assert!(!report.plan_invoked);
    assert_eq!(
        status_of(&report, "cargo.fmt").map(|check| check.status),
        Some(CheckStatus::Passed)
    );
    assert_eq!(
        status_of(&report, "env.test").map(|check| check.status),
        Some(CheckStatus::Passed)
    );
    assert_eq!(
        status_of(&report, "git.version").map(|check| check.status),
        Some(CheckStatus::Passed)
    );
    assert_eq!(
        status_of(&report, "release.archive").map(|check| check.status),
        Some(CheckStatus::NotChecked)
    );
    assert!(
        report
            .verified_locally
            .iter()
            .all(|check| { matches!(check.status, CheckStatus::Passed | CheckStatus::Failed) })
    );
    assert!(
        report
            .not_verified
            .iter()
            .all(|check| check.status == CheckStatus::NotChecked)
    );
    for id in [
        "aws_account",
        "release_v0_1_0",
        "github_oidc",
        "route53",
        "up_approve",
        "terraform_apply",
        "terraform.plan",
        "app.install",
        "local.runtime",
    ] {
        assert_eq!(
            status_of(&report, id).map(|check| check.status),
            Some(CheckStatus::NotChecked),
            "{id}"
        );
    }
    let calls = fs::read_to_string(project.join("calls.log"))?;
    assert!(calls.lines().all(|line| !line.contains("apply")));
    assert!(calls.contains("access: fmt -check -recursive"));
    assert!(calls.contains("env: test -no-color"));
    let html = fs::read_to_string(&report.html_path)?;
    assert!(html.contains("Verified locally"));
    assert!(html.contains("Not verified"));
    assert!(html.contains("v0.1.0"));
    assert!(!html.contains("deployed successfully"));
    Ok(())
}

#[tokio::test]
async fn a_failed_cargo_check_still_finishes_the_report() -> TestResult {
    let root = tempfile::tempdir()?;
    let project = root.path().join("project");
    generated_project(&project)?;
    let cargo = root.path().join("cargo");
    script(
        &cargo,
        "#!/bin/sh\ncase \"$1\" in clippy) exit 1;; esac\nexit 0\n",
    )?;
    let terraform = terraform_link(root.path())?;
    let source = root.path().join("source");
    fs::create_dir(&source)?;
    source_checkout(&source)?;
    let mut options = options(root.path(), &project, &cargo, &terraform, false, false);
    options.source = Some(source);
    let report = execute(&options).await?;
    assert_eq!(report.status, ReportStatus::LocalChecksFailed);
    assert_eq!(
        status_of(&report, "cargo.clippy").map(|check| check.status),
        Some(CheckStatus::Failed)
    );
    assert_eq!(
        status_of(&report, "cargo.test").map(|check| check.status),
        Some(CheckStatus::Passed)
    );
    assert!(report.html_path.ends_with("verify-report.html"));
    let html = fs::read_to_string(&report.html_path)?;
    assert!(html.contains("<h1>Local checks failed</h1>"));
    assert!(html.contains("<h2>Verified locally</h2>"));
    assert!(html.contains("<h2>Not verified</h2>"));
    assert!(html.contains("cargo.clippy"));
    assert!(html.contains(">Failed</span>"));
    for id in [
        "aws_account",
        "release_v0_1_0",
        "github_oidc",
        "route53",
        "up_approve",
        "terraform_apply",
        "terraform.plan",
    ] {
        assert!(html.contains(id), "{id}");
        assert_eq!(
            status_of(&report, id).map(|check| check.status),
            Some(CheckStatus::NotChecked),
            "{id}"
        );
    }
    assert!(html.contains("<footer>"));
    assert!(html.contains("Offline checks are not live AWS"));
    assert!(html.trim_end().ends_with("</html>"));
    assert!(!report.aws_sdk_called);
    assert_eq!(report.terraform_apply, "not_run");
    Ok(())
}

#[tokio::test]
async fn plan_is_opt_in_and_never_apply() -> TestResult {
    let root = tempfile::tempdir()?;
    let project = root.path().join("project");
    generated_project(&project)?;
    let cargo = root.path().join("cargo");
    script(&cargo, "#!/bin/sh\nexit 0\n")?;
    let terraform = terraform_link(root.path())?;
    let source = root.path().join("source");
    fs::create_dir(&source)?;
    source_checkout(&source)?;
    let mut options = options(root.path(), &project, &cargo, &terraform, true, false);
    options.source = Some(source);
    let report = execute(&options).await?;
    assert!(report.plan_invoked);
    assert_eq!(report.terraform_apply, "not_run");
    assert_eq!(
        status_of(&report, "base.plan").map(|check| check.status),
        Some(CheckStatus::Passed)
    );
    assert!(status_of(&report, "terraform.plan").is_none());
    let calls = fs::read_to_string(project.join("calls.log"))?;
    assert!(calls.lines().all(|line| !line.contains("apply")));
    assert!(calls.contains("access: plan -input=false -lock=false -refresh=false -no-color"));
    assert!(calls.contains("env: plan -input=false -lock=false -refresh=false -no-color"));
    let html = fs::read_to_string(root.path().join("verify-report.html"))?;
    assert!(html.contains("may have used ambient credentials"));
    Ok(())
}

#[tokio::test]
async fn the_source_checkout_uses_example_settings_and_removes_the_project() -> TestResult {
    let root = tempfile::tempdir()?;
    source_checkout(root.path())?;
    let cargo = root.path().join("cargo");
    script(&cargo, "#!/bin/sh\nexit 0\n")?;
    let terraform = terraform_link(root.path())?;
    let mut options = options(root.path(), root.path(), &cargo, &terraform, false, false);
    options.invocation_dir = root.path().to_path_buf();
    let report = execute(&options).await?;
    let settings = status_of(&report, "project.settings").ok_or("missing project.settings")?;
    assert_eq!(settings.status, CheckStatus::Passed);
    assert!(settings.detail.contains("123456789012"));
    assert!(settings.detail.contains("not an operator account"));
    assert!(settings.detail.contains("removed it after the checks"));
    assert_eq!(
        status_of(&report, "bootstrap.validate").map(|check| check.status),
        Some(CheckStatus::Passed)
    );
    assert_eq!(
        status_of(&report, "plugin.list").map(|check| check.status),
        Some(CheckStatus::Passed)
    );
    assert_eq!(report.status, ReportStatus::LocalChecksPassed);
    assert!(
        report
            .verified_locally
            .iter()
            .all(|check| !check.detail.contains(" apply"))
    );
    Ok(())
}

#[tokio::test]
async fn runtime_failure_is_recorded_without_calling_apply() -> TestResult {
    let root = tempfile::tempdir()?;
    let project = root.path().join("project");
    generated_project(&project)?;
    fs::create_dir(project.join("app"))?;
    let log = root.path().join("app.log");
    let corepack = root.path().join("corepack");
    script(
        &corepack,
        &format!(
            "#!/bin/sh\nprintf '%s|%s\\n' \"$*\" \"$NODE_OPTIONS\" >> '{}'\nexit 0\n",
            log.display()
        ),
    )?;
    let cargo = root.path().join("cargo");
    script(&cargo, "#!/bin/sh\nexit 0\n")?;
    let terraform = terraform_link(root.path())?;
    let mut options = options(root.path(), &project, &cargo, &terraform, false, true);
    options.corepack = corepack;
    let postgres_bin = root.path().join("empty-postgres");
    fs::create_dir(&postgres_bin)?;
    options.postgres_bin = Some(postgres_bin);
    let report = execute(&options).await?;
    assert_eq!(report.status, ReportStatus::LocalChecksFailed);
    assert_eq!(
        status_of(&report, "app.install").map(|check| check.status),
        Some(CheckStatus::Passed)
    );
    assert_eq!(
        status_of(&report, "local.runtime").map(|check| check.status),
        Some(CheckStatus::Failed)
    );
    let app_log = fs::read_to_string(log)?;
    assert!(
        app_log.contains("yarn install --immutable|--no-node-snapshot --max-old-space-size=4096")
    );
    let calls = fs::read_to_string(project.join("calls.log"))?;
    assert!(calls.lines().all(|line| !line.contains("apply")));
    Ok(())
}

#[tokio::test]
async fn missing_context_is_a_precondition_and_a_bad_source_is_invalid() -> TestResult {
    let root = tempfile::tempdir()?;
    let cargo = root.path().join("cargo");
    script(&cargo, "#!/bin/sh\nexit 0\n")?;
    let terraform = terraform_link(root.path())?;
    let missing = execute(&options(
        root.path(),
        root.path(),
        &cargo,
        &terraform,
        false,
        false,
    ))
    .await;
    assert_eq!(
        missing.map(|_| ()).map_err(|error| error.code()),
        Err("PRECONDITION_FAILED")
    );
    let mut bad = options(root.path(), root.path(), &cargo, &terraform, false, false);
    let missing_source = root.path().join("missing-source");
    fs::create_dir(&missing_source)?;
    bad.source = Some(missing_source);
    let invalid = execute(&bad).await;
    assert_eq!(
        invalid.map(|_| ()).map_err(|error| error.code()),
        Err("INVALID_INPUT")
    );
    Ok(())
}
