//! Local operator report for the CLI and Terraform path.
//!
//! The command writes one JSON document and an HTML file. It does not call the
//! AWS SDK, does not run `terraform apply`, and does not publish a release.
mod html;

use crate::{
    check::{self, APP_STEPS, TERRAFORM_STEPS},
    container::ContainerEngine,
    ctx::{EventStatus, emit_event},
    error::{Error, Result},
    settings::{NetworkSettings, Settings, ValidatedSettings},
    template, terraform,
};
use clap::Args;
use serde::Serialize;
use std::{
    fs,
    future::Future,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const PLAN_ARGS: &[&str] = &[
    "plan",
    "-input=false",
    "-lock=false",
    "-refresh=false",
    "-no-color",
];
const CARGO_CHECKS: &[(&str, &[&str], Duration)] = &[
    (
        "cargo.fmt",
        &["fmt", "--all", "--", "--check"],
        Duration::from_mins(10),
    ),
    (
        "cargo.check",
        &["check", "--locked", "--workspace", "--all-targets"],
        Duration::from_mins(30),
    ),
    (
        "cargo.clippy",
        &[
            "clippy",
            "--locked",
            "--workspace",
            "--lib",
            "--bins",
            "--",
            "-D",
            "warnings",
        ],
        Duration::from_mins(30),
    ),
    (
        "cargo.test",
        &["test", "--locked", "--workspace"],
        Duration::from_mins(45),
    ),
];

#[derive(Args, Clone, Debug)]
pub struct VerifyArgs {
    /// HTML file to write. Default: `verify-report.html` in the current directory.
    #[arg(long, default_value = "verify-report.html")]
    pub report: PathBuf,
    /// Also run the offline application build and PostgreSQL 16 rehearsal.
    #[arg(long)]
    pub runtime: bool,
    /// Directory containing PostgreSQL 16 tools, instead of searching PATH.
    #[arg(long, requires = "runtime")]
    pub postgres_bin: Option<PathBuf>,
    /// Run `terraform plan` in each stack. Does not write a plan file and does not apply.
    #[arg(long)]
    pub plan: bool,
    /// CLI source checkout. Default: search upward from the project and the current directory.
    #[arg(long)]
    pub source: Option<PathBuf>,
}

struct Options {
    project: PathBuf,
    invocation_dir: PathBuf,
    source: Option<PathBuf>,
    terraform: PathBuf,
    cargo: PathBuf,
    corepack: PathBuf,
    report_path: PathBuf,
    runtime: bool,
    postgres_bin: Option<PathBuf>,
    plan: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ReportStatus {
    LocalChecksPassed,
    LocalChecksFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum CheckStatus {
    Passed,
    Failed,
    NotChecked,
}

#[derive(Debug, Clone, Serialize)]
struct Check {
    id: String,
    status: CheckStatus,
    detail: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    status: ReportStatus,
    summary: String,
    /// False for every report this command builds. `--plan` can still let the
    /// Terraform binary use ambient credentials; that is `plan_invoked`.
    aws_sdk_called: bool,
    terraform_apply: &'static str,
    plan_invoked: bool,
    html_path: String,
    verified_locally: Vec<Check>,
    not_verified: Vec<Check>,
}

pub async fn run(settings: &Settings, args: &VerifyArgs) -> Result<serde_json::Value> {
    let invocation_dir =
        std::env::current_dir().map_err(|error| Error::state_failed(error.to_string()))?;
    let report = execute(&Options {
        project: settings.project.clone(),
        invocation_dir,
        source: args.source.clone(),
        terraform: settings.terraform_path(),
        cargo: PathBuf::from("cargo"),
        corepack: PathBuf::from("corepack"),
        report_path: args.report.clone(),
        runtime: args.runtime,
        postgres_bin: args.postgres_bin.clone(),
        plan: args.plan,
    })
    .await?;
    if report.status == ReportStatus::LocalChecksFailed {
        return Err(Error::VerifyFailed(Box::new(report)));
    }
    serde_json::to_value(report).map_err(|error| Error::state_failed(error.to_string()))
}

async fn execute(options: &Options) -> Result<Report> {
    let source = resolve_source(options)?;
    let generated = is_generated_project(&options.project);
    if source.is_none() && !generated {
        return Err(Error::precondition_failed(
            "`verify` needs the backstage-aws source checkout or a generated project with infra/access, infra/bootstrap, infra/base, and infra/env",
        ));
    }
    let rendered = if generated {
        None
    } else {
        Some(render_example_project()?)
    };
    let project = rendered.as_ref().map_or_else(
        || options.project.clone(),
        |directory| directory.path().join("project"),
    );
    let mut verified = Vec::new();
    let mut skipped = Vec::new();
    verified.push(Check {
        id: "project.settings".to_owned(),
        status: CheckStatus::Passed,
        detail: project_detail(rendered.is_some(), &project),
    });
    cargo_checks(options, source.as_deref(), &mut verified, &mut skipped).await?;
    let version_ok = terraform_version(options, &mut verified).await?;
    let plan_ran = if version_ok {
        terraform_stacks(options, &project, &mut verified, &mut skipped).await?
    } else {
        skip_stacks(
            &mut skipped,
            "skipped because Terraform 1.17.2 was not confirmed",
        );
        if options.plan {
            skipped.push(not_checked(
                "terraform.plan",
                "--plan was set, but terraform plan did not start because Terraform 1.17.2 was not confirmed. terraform apply was not run.",
            ));
        }
        false
    };
    runtime_checks(options, &project, &mut verified, &mut skipped).await?;
    drop(rendered);
    skipped.extend(live_blockers(options.plan));
    let failed = verified
        .iter()
        .any(|check| check.status == CheckStatus::Failed);
    let status = if failed {
        ReportStatus::LocalChecksFailed
    } else {
        ReportStatus::LocalChecksPassed
    };
    let report = Report {
        status,
        summary: summary(failed, plan_ran),
        aws_sdk_called: false,
        terraform_apply: "not_run",
        plan_invoked: plan_ran,
        html_path: options.report_path.display().to_string(),
        verified_locally: verified,
        not_verified: skipped,
    };
    write_report(&options.report_path, &html::render(&report))?;
    Ok(report)
}

fn resolve_source(options: &Options) -> Result<Option<PathBuf>> {
    if let Some(source) = &options.source {
        return if is_source_checkout(source) {
            Ok(Some(source.clone()))
        } else {
            Err(Error::invalid_input(format!(
                "{} is not a backstage-aws source checkout",
                source.display()
            )))
        };
    }
    Ok(find_source(&options.project).or_else(|| find_source(&options.invocation_dir)))
}

fn is_source_checkout(path: &Path) -> bool {
    path.join("Cargo.toml").is_file()
        && path.join("rust-toolchain.toml").is_file()
        && path.join("template/infra/access").is_dir()
        && path.join("crates/backstage_aws").is_dir()
}

fn find_source(start: &Path) -> Option<PathBuf> {
    // Walk an absolute path so a relative project cannot fall through to the
    // process working directory and run Cargo against an unrelated checkout.
    let mut current = start.canonicalize().ok()?;
    loop {
        if is_source_checkout(&current) {
            return Some(current);
        }
        if !current.pop() {
            return None;
        }
    }
}

fn is_generated_project(path: &Path) -> bool {
    ["access", "bootstrap", "base", "env"]
        .into_iter()
        .all(|stack| path.join("infra").join(stack).is_dir())
}

fn stack_names() -> impl Iterator<Item = &'static str> {
    std::iter::once("access").chain(terraform::Stack::ALL.map(terraform::Stack::name))
}

fn project_detail(example: bool, project: &Path) -> String {
    if example {
        format!(
            "Rendered a temporary project with example settings (account 123456789012, domain portal.example.com) and removed it after the checks. Those values are not an operator account and were not sent to AWS. Path during the checks: {}.",
            project.display()
        )
    } else {
        format!(
            "Checked the generated project at {}. Terraform init used -backend=false. Settings in that project were not sent to AWS.",
            project.display()
        )
    }
}

fn render_example_project() -> Result<tempfile::TempDir> {
    let parent = tempfile::tempdir().map_err(|error| Error::state_failed(error.to_string()))?;
    let project = parent.path().join("project");
    template::render_template(&example_settings(project.clone())?, &project)?;
    Ok(parent)
}

fn example_settings(project: PathBuf) -> Result<ValidatedSettings> {
    Settings {
        project,
        container_engine: ContainerEngine::Docker,
        name: "example-portal".to_owned(),
        aws_account_id: "123456789012".to_owned(),
        aws_region: "us-east-1".to_owned(),
        domain_name: "portal.example.com".to_owned(),
        route53_zone_id: "Z123456789ABC".to_owned(),
        github_repository: "example-owner/example-portal".to_owned(),
        owner_github_id: "123456789".to_owned(),
        budget_email: Some("budget@example.com".to_owned()),
        alert_email: Some("alerts@example.com".to_owned()),
        allowed_ingress_cidrs: vec!["192.0.2.0/24".to_owned()],
        environment: "preview".to_owned(),
        pull_request: None,
        namespace: None,
        hostname: None,
        auth_mode: None,
        spot: None,
        monthly_budget_usd: 100,
        account_baseline: true,
        network: NetworkSettings {
            nat_gateways: 0,
            fck_nat: false,
            fck_nat_ami_id: None,
            database_instance_class: "db.t4g.micro".to_owned(),
            database_multi_az: false,
        },
        desired_count: 1,
        cpu_architecture: "X86_64".to_owned(),
        database_pool_max: 5,
        skip_final_snapshot: false,
        final_snapshot_identifier: String::new(),
        max_high_findings: 0,
        max_critical_findings: 0,
        plugin_secrets: Vec::new(),
        github_oidc_provider_arn: None,
        terraform: None,
        approve: false,
    }
    .validate()
}

async fn cargo_checks(
    options: &Options,
    source: Option<&Path>,
    verified: &mut Vec<Check>,
    skipped: &mut Vec<Check>,
) -> Result<()> {
    let Some(source) = source else {
        for (id, args, _) in CARGO_CHECKS {
            skipped.push(not_checked(
                id,
                &format!(
                    "not run; {} needs the CLI source checkout. Command: {}",
                    id,
                    command_line("cargo", args)
                ),
            ));
        }
        return Ok(());
    };
    for (id, args, limit) in CARGO_CHECKS {
        let command = command_line("cargo", args);
        let cargo = options.cargo.clone();
        let directory = source.to_path_buf();
        let arguments = (*args).to_vec();
        verified.push(
            run_check(id, &command, async move {
                crate::process::run(cargo.as_os_str(), &arguments, &directory, None, *limit).await
            })
            .await?,
        );
    }
    Ok(())
}

async fn terraform_version(options: &Options, verified: &mut Vec<Check>) -> Result<bool> {
    let terraform = options.terraform.clone();
    let check = run_check("terraform.version", "terraform version -json", async move {
        terraform::verify_version(&terraform).await
    })
    .await?;
    let ok = check.status == CheckStatus::Passed;
    verified.push(check);
    Ok(ok)
}

async fn terraform_stacks(
    options: &Options,
    project: &Path,
    verified: &mut Vec<Check>,
    skipped: &mut Vec<Check>,
) -> Result<bool> {
    let mut plan_ran = false;
    for stack in stack_names() {
        let directory = project.join("infra").join(stack);
        let mut init_passed = false;
        for (step, args) in TERRAFORM_STEPS {
            let id = format!("{stack}.{step}");
            let command = command_line("terraform", args);
            let terraform = options.terraform.clone();
            let cwd = directory.clone();
            let arguments = args.to_vec();
            let check = run_check(&id, &command, async move {
                check::run_terraform_step(&terraform, &cwd, &arguments).await
            })
            .await?;
            if step == "init" && check.status == CheckStatus::Passed {
                init_passed = true;
            }
            verified.push(check);
        }
        if record_plan(options, stack, &directory, init_passed, verified, skipped).await? {
            plan_ran = true;
        }
    }
    Ok(plan_ran)
}

async fn record_plan(
    options: &Options,
    stack: &str,
    directory: &Path,
    init_passed: bool,
    verified: &mut Vec<Check>,
    skipped: &mut Vec<Check>,
) -> Result<bool> {
    let id = format!("{stack}.plan");
    if !options.plan {
        return Ok(false);
    }
    if !init_passed {
        skipped.push(not_checked(
            &id,
            "skipped because terraform init did not pass. terraform plan and terraform apply were not run",
        ));
        return Ok(false);
    }
    let command = command_line("terraform", PLAN_ARGS);
    let terraform = options.terraform.clone();
    let cwd = directory.to_path_buf();
    verified.push(
        run_check(&id, &command, async move {
            check::run_terraform_step(&terraform, &cwd, PLAN_ARGS).await
        })
        .await?,
    );
    Ok(true)
}

fn skip_stacks(skipped: &mut Vec<Check>, reason: &str) {
    for stack in stack_names() {
        for (step, _) in TERRAFORM_STEPS {
            skipped.push(not_checked(&format!("{stack}.{step}"), reason));
        }
    }
}

async fn runtime_checks(
    options: &Options,
    project: &Path,
    verified: &mut Vec<Check>,
    skipped: &mut Vec<Check>,
) -> Result<()> {
    if !options.runtime {
        for (step, args) in APP_STEPS {
            skipped.push(not_checked(
                &format!("app.{step}"),
                &format!(
                    "not run. Pass --runtime to run {}. {}",
                    command_line("corepack", args),
                    "This rehearses the offline application check and does not call AWS."
                ),
            ));
        }
        skipped.push(not_checked(
            "local.runtime",
            "not run. Pass --runtime to rehearse PostgreSQL 16 backup/restore and the built app offline. This is not RDS recovery.",
        ));
        return Ok(());
    }
    let mut app_passed = true;
    for (step, args) in APP_STEPS {
        let id = format!("app.{step}");
        let command = command_line("corepack", args);
        let corepack = options.corepack.clone();
        let app = project.join("app");
        let arguments = args.to_vec();
        let check = run_check(&id, &command, async move {
            check::run_app_step(corepack.as_os_str(), &app, &arguments).await
        })
        .await?;
        if check.status == CheckStatus::Failed {
            app_passed = false;
        }
        verified.push(check);
    }
    if !app_passed {
        skipped.push(not_checked(
            "local.runtime",
            "skipped because the application build did not pass",
        ));
        return Ok(());
    }
    let project = project.to_path_buf();
    let postgres_bin = options.postgres_bin.clone();
    verified.push(
        run_check("local.runtime", "check --runtime", async move {
            crate::local_check::run(&project, postgres_bin.as_deref())
                .await
                .map(drop)
        })
        .await?,
    );
    Ok(())
}

fn live_blockers(plan_invoked: bool) -> Vec<Check> {
    let mut blockers = vec![
        not_checked(
            "aws_account",
            "No AWS API was called. A real account and short-lived credentials are still required before bootstrap or up.",
        ),
        not_checked(
            "release_v0_1_0",
            "Release v0.1.0 and its GitHub attestation were not checked. Generated workflows require that attested release. This command does not publish it.",
        ),
        not_checked(
            "github_oidc",
            "The GitHub OIDC provider and deploy role were not created or read.",
        ),
        not_checked(
            "route53",
            "Route 53 delegation was not checked. With a domain, confirm the hosted zone name servers before base.",
        ),
        not_checked(
            "up_approve",
            "up --approve was not run. That command creates AWS resources.",
        ),
        not_checked("terraform_apply", "terraform apply was not run."),
    ];
    if !plan_invoked {
        blockers.push(not_checked(
            "terraform.plan",
            "terraform plan was not run. Pass --plan to opt in. Plan does not write a plan file, does not apply, and is not a deploy. It may use ambient AWS credentials if you pass the flag.",
        ));
    }
    blockers
}

fn summary(failed: bool, plan_invoked: bool) -> String {
    let mut text = if failed {
        "One or more local checks failed. This is not an AWS deployment result."
    } else {
        "Every local check that ran passed. The Not verified section lists checks that did not run. They are not evidence of an AWS deployment."
    }
    .to_owned();
    if plan_invoked {
        text.push_str(
            " terraform plan was invoked and may have used ambient credentials. terraform apply was not run.",
        );
    }
    text
}

fn command_line(program: &str, args: &[&str]) -> String {
    let mut line = program.to_owned();
    for arg in args {
        line.push(' ');
        line.push_str(arg);
    }
    line
}

async fn run_check(
    id: &str,
    command: &str,
    work: impl Future<Output = Result<()>>,
) -> Result<Check> {
    let started = Instant::now();
    emit_event(id, EventStatus::Started, started)?;
    let outcome = work.await;
    let event = if outcome.is_ok() {
        EventStatus::Ok
    } else {
        EventStatus::Failed
    };
    emit_event(id, event, started)?;
    Ok(match outcome {
        Ok(()) => passed(id, command),
        Err(error) => failed(id, &format!("{command}: {error}")),
    })
}

fn passed(id: &str, detail: &str) -> Check {
    Check {
        id: id.to_owned(),
        status: CheckStatus::Passed,
        detail: detail.to_owned(),
    }
}

fn failed(id: &str, detail: &str) -> Check {
    Check {
        id: id.to_owned(),
        status: CheckStatus::Failed,
        detail: detail.to_owned(),
    }
}

fn not_checked(id: &str, detail: &str) -> Check {
    Check {
        id: id.to_owned(),
        status: CheckStatus::NotChecked,
        detail: detail.to_owned(),
    }
}

fn write_report(path: &Path, html: &str) -> Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|error| Error::state_failed(error.to_string()))?;
    }
    fs::write(path, html).map_err(|error| Error::state_failed(error.to_string()))
}

#[cfg(test)]
mod tests;
