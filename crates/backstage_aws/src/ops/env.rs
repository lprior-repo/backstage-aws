//! Per-namespace environments: up, down, list, status, restart.
use crate::{
    ctx::{Ctx, StepTiming, poll, step, write_summary_to},
    db,
    error::{Error, Result},
    github,
    terraform::{self, Stack, output_str},
};
use aws_sdk_ecs::types::{Deployment, DeploymentRolloutState, Service};
mod readiness;
use readiness::{NetworkProbe, Readiness, any_healthy, decide, network_probe, service_steady};
use serde::Serialize;
use serde_json::Value;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_secs(3);
/// Fifteen minutes of polling for a rollout, five for target health.
const ROLLOUT_POLLS: u32 = 300;
const HEALTH_POLLS: u32 = 100;
const MAX_LIST_PAGES: u32 = 1000;
/// `terraform destroy` validates its variables but never deploys the image.
const NO_IMAGE: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
const ENV_ALLOW_PRODUCTION_DESTROY: &str = "BACKSTAGE_AWS_ALLOW_PRODUCTION_DESTROY";

#[derive(Serialize)]
pub(crate) struct EnvUpResult {
    namespace: String,
    url: String,
    image_digest: String,
    timings: Vec<StepTiming>,
    /// The pull-request comment announcing the environment, when one was written.
    comment_url: Option<String>,
    /// A best-effort request through the load balancer; it never decides readiness.
    network_probe: NetworkProbe,
}
#[derive(Serialize)]
pub(crate) struct EnvDownResult {
    namespace: String,
    destroyed: bool,
    comment_url: Option<String>,
}
#[derive(Serialize)]
pub(crate) struct EnvListResult {
    namespaces: Vec<String>,
}
#[derive(Serialize)]
pub(crate) struct EnvStatusResult {
    namespace: String,
    url: String,
    service_status: String,
    running_count: i32,
    image_digest: String,
    ready: bool,
    network_probe: NetworkProbe,
}
#[derive(Serialize)]
pub(crate) struct EnvRestartResult {
    namespace: String,
    url: String,
    service: String,
    timings: Vec<StepTiming>,
    network_probe: NetworkProbe,
}

pub(crate) async fn env_up(ctx: &Ctx, digest: Option<&str>, scan: bool) -> Result<EnvUpResult> {
    ctx.require_approval()?;
    let started = Instant::now();
    let mut timings = Vec::new();
    // The image and the database do not depend on each other, so the build
    // and the clone task run at the same time.
    let image = async {
        match digest {
            Some(digest) => super::build::validate_digest(digest).map(|()| digest.to_owned()),
            None => Ok(super::build(ctx, None).await?.image_digest),
        }
    };
    let (image, database) = tokio::join!(
        step("image.build", image),
        step("database.clone", db::clone_database(ctx))
    );
    let outcome: Result<(String, Value, NetworkProbe)> = async {
        let (image, build_timing) = image?;
        timings.push(build_timing);
        timings.push(database?.1);
        if scan {
            timings.push(step("image.scan", super::scan(ctx, &image)).await?.1);
        }
        let vars = ctx.settings.env_tfvars(&image);
        let apply = terraform::apply(ctx, Stack::Env, &vars);
        timings.push(step("terraform.apply", apply).await?.1);
        let outputs = terraform::required_outputs(ctx, Stack::Env).await?;
        timings.push(step("ecs.rollout", wait_rollout(ctx, &outputs)).await?.1);
        timings.push(step("alb.healthy", wait_healthy(ctx, &outputs)).await?.1);
        let network_probe = probe(ctx, &outputs).await;
        Ok((image, outputs, network_probe))
    }
    .await;
    let summary_write = write_summary_to(ctx.summary_path.as_deref(), &timings);
    let (image, outputs, network_probe) = outcome?;
    summary_write?;
    let url = output_str(&outputs, "url")?.to_owned();
    let seconds = started.elapsed().as_secs();
    let text = format!(
        "### Your on-demand environment is ready\n\n**{url}**\n\n\
         | | |\n|---|---|\n| Namespace | `{}` |\n| Image | `{image}` |\n| Ready in | {} min {} s |\n\n\
         Every push to this pull request redeploys it. Closing the pull request removes it.",
        ctx.settings.namespace,
        seconds / 60,
        seconds % 60,
    );
    Ok(EnvUpResult {
        comment_url: github::comment(ctx, &text).await?,
        namespace: ctx.settings.namespace.clone(),
        url,
        image_digest: image,
        timings,
        network_probe,
    })
}

/// Removes the environment. Every step is safe to repeat, so an interrupted
/// teardown is finished by running the command again.
fn guard_production_destroy(namespace: &str, allow_env: Option<&str>) -> Result<()> {
    if namespace == "production" && allow_env != Some("true") {
        return Err(Error::precondition_failed(format!(
            "refusing to destroy the `production` namespace; set {ENV_ALLOW_PRODUCTION_DESTROY}=true to confirm"
        )));
    }
    Ok(())
}

pub(crate) async fn env_down(ctx: &Ctx) -> Result<EnvDownResult> {
    ctx.require_approval()?;
    guard_production_destroy(
        &ctx.settings.namespace,
        std::env::var(ENV_ALLOW_PRODUCTION_DESTROY).ok().as_deref(),
    )?;
    let state = terraform::outputs(ctx, Stack::Env).await?;
    if let Some(outputs) = &state {
        // Destroy first so no task is connected when the database is dropped.
        let image = outputs.get("image_digest").and_then(Value::as_str);
        let vars = ctx
            .settings
            .env_tfvars(image.map_or(NO_IMAGE, crate::fallback::str_pass_through));
        terraform::destroy(ctx, Stack::Env, &vars).await?;
    }
    db::drop_database(ctx).await?;
    ctx.s3
        .delete_object()
        .bucket(ctx.settings.state_bucket())
        .key(ctx.settings.env_state_key())
        .send()
        .await
        .map_err(|error| Error::aws_failed("s3", "DeleteObject", error.to_string()))?;
    let namespace = ctx.settings.namespace.clone();
    let text = format!(
        "### On-demand environment removed\n\n`{namespace}`, its database, and its Terraform state are deleted."
    );
    Ok(EnvDownResult {
        comment_url: github::comment(ctx, &text).await?,
        namespace,
        destroyed: state.is_some(),
    })
}

pub(crate) async fn env_list(ctx: &Ctx) -> Result<EnvListResult> {
    let mut pages = ctx
        .s3
        .list_objects_v2()
        .bucket(ctx.settings.state_bucket())
        .prefix("env/")
        .into_paginator()
        .send();
    let mut namespaces = Vec::new();
    for _ in 0..MAX_LIST_PAGES {
        let Some(page) = pages.next().await else {
            return Ok(EnvListResult { namespaces });
        };
        let page =
            page.map_err(|error| Error::aws_failed("s3", "ListObjectsV2", error.to_string()))?;
        namespaces.extend(page.contents().iter().filter_map(|object| {
            let name = object
                .key()?
                .strip_prefix("env/")?
                .strip_suffix(".tfstate")?;
            Some(name.to_owned())
        }));
    }
    Err(Error::precondition_failed(
        "more environment state objects than this command lists",
    ))
}

pub(crate) async fn env_status(ctx: &Ctx) -> Result<EnvStatusResult> {
    let outputs = terraform::required_outputs(ctx, Stack::Env).await?;
    let service = describe_service(ctx, &outputs).await?;
    let steady = service_steady(&service);
    let healthy = steady && has_healthy_target(ctx, &outputs).await?;
    let ready = decide(steady, healthy) == Readiness::Ready;
    Ok(EnvStatusResult {
        namespace: ctx.settings.namespace.clone(),
        url: output_str(&outputs, "url")?.to_owned(),
        service_status: service
            .status()
            .map_or_else(|| "UNKNOWN".to_owned(), std::borrow::ToOwned::to_owned),
        running_count: service.running_count(),
        image_digest: output_str(&outputs, "image_digest")?.to_owned(),
        ready,
        network_probe: probe(ctx, &outputs).await,
    })
}

/// Forces a new ECS deployment for the target namespace and waits for the
/// rollout and load balancer target health to settle.
pub(crate) async fn env_restart(ctx: &Ctx) -> Result<EnvRestartResult> {
    ctx.require_approval()?;
    let outputs = terraform::required_outputs(ctx, Stack::Env).await?;
    let cluster = output_str(&outputs, "ecs_cluster_name")?;
    let service = output_str(&outputs, "ecs_service_name")?.to_owned();
    let mut timings = Vec::with_capacity(3);
    let (deployment_id, deploy_timing) = Box::pin(step("ecs.force-deployment", async {
        let previous = describe_service(ctx, &outputs)
            .await?
            .deployments()
            .iter()
            .find(|one| one.status() == Some("PRIMARY"))
            .and_then(Deployment::id)
            .map(str::to_owned);
        let updated = ctx
            .ecs
            .update_service()
            .cluster(cluster)
            .service(&service)
            .force_new_deployment(true)
            .send()
            .await
            .map_err(|error| Error::aws_failed("ecs", "UpdateService", error.to_string()))?;
        // The update response still reports the previous deployment as
        // PRIMARY; the forced one is ACTIVE while it rolls out, or already
        // PRIMARY if it finished inside the response.
        let id = updated.service().and_then(|svc| {
            let deployments = svc.deployments();
            let forced = |status: &str| {
                deployments.iter().find(|one| {
                    one.status() == Some(status)
                        && one.id().is_some_and(|id| previous.as_deref() != Some(id))
                })
            };
            forced("ACTIVE")
                .or_else(|| forced("PRIMARY"))
                .or_else(|| {
                    deployments
                        .iter()
                        .find(|one| one.id().is_some_and(|id| previous.as_deref() != Some(id)))
                })
                .and_then(Deployment::id)
                .map(str::to_owned)
        });
        Ok(id)
    }))
    .await?;
    timings.push(deploy_timing);
    timings.push(
        step(
            "ecs.rollout",
            wait_rollout_deployment(ctx, &outputs, deployment_id.as_deref()),
        )
        .await?
        .1,
    );
    timings.push(step("alb.healthy", wait_healthy(ctx, &outputs)).await?.1);
    let network_probe = probe(ctx, &outputs).await;
    write_summary_to(ctx.summary_path.as_deref(), &timings)?;
    Ok(EnvRestartResult {
        namespace: ctx.settings.namespace.clone(),
        url: output_str(&outputs, "url")?.to_owned(),
        service,
        timings,
        network_probe,
    })
}

/// Older state may lack the load balancer outputs; the probe is then skipped.
async fn probe(ctx: &Ctx, outputs: &Value) -> NetworkProbe {
    let text = |key: &str| {
        outputs
            .get(key)
            .and_then(Value::as_str)
            .map_or("", |text| text)
    };
    network_probe(
        text("url_scheme"),
        text("load_balancer_dns_name"),
        &ctx.settings.hostname,
    )
    .await
}

async fn describe_service(ctx: &Ctx, outputs: &Value) -> Result<Service> {
    let response = ctx
        .ecs
        .describe_services()
        .cluster(output_str(outputs, "ecs_cluster_name")?)
        .services(output_str(outputs, "ecs_service_name")?)
        .send()
        .await
        .map_err(|error| Error::aws_failed("ecs", "DescribeServices", error.to_string()))?;
    let service = response.services().first().cloned();
    service.ok_or_else(|| Error::precondition_failed("the environment's ECS service is missing"))
}

async fn wait_rollout(ctx: &Ctx, outputs: &Value) -> Result<()> {
    wait_rollout_deployment(ctx, outputs, None).await
}

async fn wait_rollout_deployment(
    ctx: &Ctx,
    outputs: &Value,
    expected_deployment: Option<&str>,
) -> Result<()> {
    let expected = output_str(outputs, "task_definition_arn")?;
    let service = output_str(outputs, "ecs_service_name")?;
    let probe = || async {
        rollout_for(
            &describe_service(ctx, outputs).await?,
            expected,
            expected_deployment,
        )
    };
    poll(
        "ECS deployment",
        service,
        POLL_INTERVAL,
        ROLLOUT_POLLS,
        probe,
    )
    .await
}

#[cfg(test)]
fn rollout(service: &Service, expected: &str) -> Result<Option<()>> {
    rollout_for(service, expected, None)
}

/// Whether the deployment of `expected` has finished. The deployment circuit
/// breaker rolls a failed deployment back by deploying the previous task
/// definition, so a different primary task definition is a failure too.
fn rollout_for(
    service: &Service,
    expected: &str,
    expected_deployment: Option<&str>,
) -> Result<Option<()>> {
    let deployments = service.deployments();
    let failed = |reason: &str| {
        Error::aws_failed(
            "ecs",
            "deployment",
            format!("{reason}; see the service events and the task logs"),
        )
    };
    if let Some(id) = expected_deployment
        && let Some(target) = deployments.iter().find(|one| one.id() == Some(id))
        && matches!(target.rollout_state(), Some(DeploymentRolloutState::Failed))
    {
        return Err(failed(
            target
                .rollout_state_reason()
                .map_or_else(|| "the deployment failed", |reason| reason),
        ));
    }
    let Some(primary) = deployments
        .iter()
        .find(|one| one.status() == Some("PRIMARY"))
    else {
        return Ok(None);
    };
    if expected_deployment.is_some_and(|id| primary.id() != Some(id)) {
        return Ok(None);
    }
    if primary.task_definition() != Some(expected) {
        return Err(failed("the deployment was rolled back"));
    }
    match primary.rollout_state() {
        Some(DeploymentRolloutState::Completed) => Ok(Some(())),
        Some(DeploymentRolloutState::Failed) => Err(failed(
            primary
                .rollout_state_reason()
                .map_or_else(|| "the deployment failed", |reason| reason),
        )),
        _ => Ok(None),
    }
}

/// Waits until the load balancer itself reports a healthy target. Its health
/// check is the readiness endpoint, and unlike this process it is always
/// allowed through the ingress allowlist.
async fn wait_healthy(ctx: &Ctx, outputs: &Value) -> Result<()> {
    let group = output_str(outputs, "target_group_arn")?;
    let probe = || async { Ok(has_healthy_target(ctx, outputs).await?.then_some(())) };
    poll(
        "load balancer health check",
        group,
        POLL_INTERVAL,
        HEALTH_POLLS,
        probe,
    )
    .await
}

async fn has_healthy_target(ctx: &Ctx, outputs: &Value) -> Result<bool> {
    let response = ctx
        .elb
        .describe_target_health()
        .target_group_arn(output_str(outputs, "target_group_arn")?)
        .send()
        .await
        .map_err(|error| {
            Error::aws_failed(
                "elasticloadbalancing",
                "DescribeTargetHealth",
                error.to_string(),
            )
        })?;
    Ok(any_healthy(response.target_health_descriptions()))
}

#[cfg(test)]
mod tests;
