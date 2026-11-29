use super::{Cli, Command};
use clap::Parser;

type TestResult<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

#[test]
fn fck_nat_flags_parse_as_global_settings() -> TestResult {
    let parsed = Cli::try_parse_from([
        "backstage-aws",
        "--fck-nat",
        "true",
        "--fck-nat-ami-id",
        "ami-1234abcd",
        "setup",
    ])?;
    assert!(matches!(parsed.command, Command::Setup(_)));
    assert!(parsed.settings.network.fck_nat);
    assert_eq!(
        parsed.settings.network.fck_nat_ami_id.as_deref(),
        Some("ami-1234abcd")
    );
    Ok(())
}

#[test]
fn verify_flags_parse_without_deployment_settings() -> TestResult {
    let parsed = Cli::try_parse_from([
        "backstage-aws",
        "verify",
        "--report",
        "out.html",
        "--plan",
        "--runtime",
        "--postgres-bin",
        "/usr/lib/postgresql/16/bin",
        "--source",
        "/src/backstage-aws",
    ])?;
    let Command::Verify(args) = parsed.command else {
        return Err("verify arguments were not parsed".into());
    };
    assert!(args.plan);
    assert!(args.runtime);
    assert_eq!(args.report, std::path::PathBuf::from("out.html"));
    assert_eq!(
        args.postgres_bin.as_deref(),
        Some(std::path::Path::new("/usr/lib/postgresql/16/bin"))
    );
    Ok(())
}

#[test]
fn fck_nat_explicit_false_is_accepted() -> TestResult {
    let explicit = Cli::try_parse_from(["backstage-aws", "--fck-nat", "false", "setup"])?;
    assert!(!explicit.settings.network.fck_nat);
    Ok(())
}
