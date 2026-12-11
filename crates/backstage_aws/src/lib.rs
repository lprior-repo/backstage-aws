#![forbid(unsafe_code)]
mod app_config;
pub mod check;
pub mod cli;
pub mod container;
pub mod ctx;
pub mod db;
mod dev;
pub mod error;
mod fallback;
pub mod github;
mod local_check;
pub mod onboarding;
pub mod ops;
mod plugin;
pub mod process;
mod release_check;
pub mod settings;
pub mod template;
pub mod terraform;
mod verify;
use crate::{
    cli::{Cli, command_name},
    ctx::{Ctx, OutputFormat, print_failure, print_success},
    error::{Error, Result},
};
use aws_config::BehaviorVersion;
use clap::{Parser, error::ErrorKind};
use std::process::ExitCode;

pub async fn run_cli() -> ExitCode {
    let args = std::env::args_os().collect::<Vec<_>>();
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) {
                return if error.print().is_ok() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(4)
                };
            }
            return output_failure(
                "unknown",
                &Error::invalid_input(error.to_string()),
                OutputFormat::from_env(),
            );
        }
    };
    let format = cli.output_format.unwrap_or_else(OutputFormat::from_env);
    let name = command_name(&cli.command);
    match Box::pin(run(cli)).await {
        Ok(result) => match print_success(name, result, format) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => ExitCode::from(error.exit_code()),
        },
        Err(error) => output_failure(name, &error, format),
    }
}

fn output_failure(command: &str, error: &Error, format: OutputFormat) -> ExitCode {
    match print_failure(command, error, format) {
        Ok(()) => ExitCode::from(error.exit_code()),
        Err(_) => ExitCode::from(4),
    }
}

async fn run(mut cli: Cli) -> Result<serde_json::Value> {
    cli.settings.load_project_env_defaults()?;
    if let cli::Command::Setup(args) = &cli.command {
        return onboarding::run(&cli.settings, args).await;
    }
    if let cli::Command::Verify(args) = &cli.command {
        // Offline report: no deployment settings, AWS SDK client, or credentials.
        return verify::run(&cli.settings, args).await;
    }
    if let cli::Command::Check {
        app,
        runtime,
        postgres_bin,
        release_archive,
    } = &cli.command
    {
        // Offline: needs neither deployment settings nor credentials.
        let request = cli::check_request(
            *app,
            *runtime,
            postgres_bin.as_deref(),
            release_archive.as_deref(),
        )?;
        let terraform = cli.settings.terraform_path();
        if request.needs_project() {
            terraform::verify_version(&terraform).await?;
        }
        let checked = check::check(&cli.settings.project, &terraform, request).await?;
        return serde_json::to_value(checked)
            .map_err(|error| Error::state_failed(error.to_string()));
    }
    if cli.command.is_project_local() {
        // Offline: edits or runs the local app; needs no deployment settings or credentials.
        return cli::project_command(&cli.settings, &cli.command).await;
    }
    let settings = cli.settings.validate()?;
    if let cli::Command::Init { output } = &cli.command {
        // Offline: renders the embedded template without loading AWS config or credentials.
        let rendered = template::render_template(&settings, output)?;
        return serde_json::to_value(rendered)
            .map_err(|error| Error::state_failed(error.to_string()));
    }
    if let cli::Command::Upgrade { apply } = &cli.command {
        // Offline: compares and updates CLI-managed template files without AWS credentials.
        let upgraded = template::upgrade(&settings, &settings.settings.project, *apply)?;
        return serde_json::to_value(upgraded)
            .map_err(|error| Error::state_failed(error.to_string()));
    }
    if let cli::Command::Up {
        seed_file,
        identity_file,
        plan: true,
    } = &cli.command
    {
        // Offline: read-only execution plan without AWS credentials.
        let planned = ops::up::plan(&settings, seed_file.as_deref(), identity_file.as_deref());
        return serde_json::to_value(planned)
            .map_err(|error| Error::state_failed(error.to_string()));
    }
    let region = aws_config::Region::new(settings.settings.aws_region.clone());
    let shared = aws_config::defaults(BehaviorVersion::latest())
        .region(region)
        .load()
        .await;
    let ctx = Ctx::new(settings, &shared);
    // `doctor` reports on Terraform itself.
    if !matches!(&cli.command, cli::Command::Doctor) {
        terraform::verify_version(&ctx.terraform).await?;
    }
    cli::dispatch(&ctx, &cli.command).await
}
