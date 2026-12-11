//! Account-level operations run from an operator workstation: `bootstrap`,
//! `base`, and `up`, which chains a first install end to end.
use crate::{
    ctx::Ctx,
    db,
    error::{Error, Result},
    settings::ValidatedSettings,
    template,
    terraform::{self, Stack},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Serialize)]
pub(crate) struct BootstrapResult {
    /// True on the first run in an account, when local state moved to S3.
    state_migrated: bool,
    /// The committed record of this environment's settings, which CI loads.
    settings_file: String,
    deploy_role_arn: String,
}

#[derive(Serialize)]
pub(crate) struct BaseResult {
    outputs: Value,
}

#[derive(Serialize)]
pub(crate) struct CostDriver {
    resource: &'static str,
    configuration: String,
    billing: &'static str,
}

#[derive(Serialize)]
pub(crate) struct UpPlan {
    mutates_aws: bool,
    account_id: String,
    region: String,
    environment: String,
    namespace: String,
    hostname: String,
    auth_mode: &'static str,
    steps: Vec<&'static str>,
    cost_drivers: Vec<CostDriver>,
}

/// Builds a read-only execution plan for `up --plan` without calling AWS.
pub(crate) fn plan(
    settings: &ValidatedSettings,
    seed: Option<&Path>,
    identity: Option<&Path>,
) -> UpPlan {
    let mut steps = vec!["doctor", "access", "bootstrap", "base"];
    if seed.is_some() {
        steps.push("seed");
    }
    if identity.is_some() {
        steps.push("secrets set-identity");
    }
    steps.push("env up");
    steps.push("publish");

    let auth_mode = if settings.settings.domain_name.is_empty() {
        "guest-http-only"
    } else {
        "github-oauth-https"
    };
    let cost_drivers = vec![
        CostDriver {
            resource: "Application Load Balancer",
            configuration: String::from("1 shared ALB (HTTP or HTTPS)"),
            billing: "fixed hourly + LCU (~$18-22/mo)",
        },
        CostDriver {
            resource: "RDS PostgreSQL 16",
            configuration: format!(
                "{}, 20 GB gp3, 7-day PITR{}",
                settings.settings.network.database_instance_class,
                if settings.settings.network.database_multi_az {
                    ", Multi-AZ"
                } else {
                    ""
                }
            ),
            billing: if settings.settings.network.database_multi_az {
                "fixed hourly x2 + storage (~$30-36/mo)"
            } else {
                "fixed hourly + storage (~$15-18/mo)"
            },
        },
        CostDriver {
            resource: "ECS Fargate",
            configuration: format!(
                "1 vCPU / 2 GB per namespace ({})",
                if settings.namespace == "production" {
                    "FARGATE on-demand"
                } else {
                    "FARGATE_SPOT"
                }
            ),
            billing: "per running namespace (~$10-35/mo)",
        },
        CostDriver {
            resource: "fck-nat (optional outbound NAT)",
            configuration: if settings.settings.network.fck_nat {
                String::from("t4g.nano instance, enabled by the fck_nat setting")
            } else {
                String::from("t4g.nano instance when enable_fck_nat = true")
            },
            billing: if settings.settings.network.fck_nat {
                "~$3/mo"
            } else {
                "~$3/mo (disabled by default)"
            },
        },
    ];

    UpPlan {
        mutates_aws: false,
        account_id: settings.settings.aws_account_id.clone(),
        region: settings.settings.aws_region.clone(),
        environment: settings.settings.environment.clone(),
        namespace: settings.namespace.clone(),
        hostname: settings.hostname.clone(),
        auth_mode,
        steps,
        cost_drivers,
    }
}

pub(crate) async fn bootstrap(ctx: &Ctx) -> Result<BootstrapResult> {
    ctx.require_approval()?;
    let settings = &ctx.settings;
    Ok(BootstrapResult {
        state_migrated: terraform::bootstrap(ctx).await?,
        settings_file: template::write_settings_file(settings, &ctx.project_dir)?,
        deploy_role_arn: settings.deploy_role_arn(),
    })
}

pub(crate) async fn base(ctx: &Ctx) -> Result<BaseResult> {
    ctx.require_approval()?;
    if ctx.settings.settings.allowed_ingress_cidrs.is_empty() {
        return Err(Error::invalid_input(
            "set --allowed-ingress-cidrs: the load balancer admits only the IPv4 networks listed there",
        ));
    }
    terraform::apply(ctx, Stack::Base, &ctx.settings.base_tfvars()).await?;
    db::initialize_database(ctx).await?;
    Ok(BaseResult {
        outputs: terraform::required_outputs(ctx, Stack::Base).await?,
    })
}

/// A first install. Sign-in credentials can only be stored once the base
/// stack has created their secret, and must be there before the first
/// deployment that uses GitHub sign-in. The project is pushed last, so the
/// workflows it triggers find the infrastructure they deploy to.
pub(crate) async fn up(ctx: &Ctx, seed: Option<&Path>, identity: Option<&Path>) -> Result<Value> {
    ctx.require_approval()?;
    let doctor = super::doctor(ctx).await?;
    let bootstrap = bootstrap(ctx).await?;
    let base = base(ctx).await?;
    let seed = match seed {
        Some(file) => Some(db::seed(ctx, file).await?),
        None => None,
    };
    if identity.is_some() {
        super::set_identity(ctx, identity).await?;
    }
    let environment = Box::pin(super::env_up(ctx, None, false)).await?;
    let publish = super::publish(ctx).await?;
    Ok(json!({
        "doctor": doctor,
        "bootstrap": bootstrap,
        "base": base,
        "seed": seed,
        "environment": environment,
        "publish": publish,
    }))
}
