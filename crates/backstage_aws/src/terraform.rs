//! Terraform 1.17.2: version check and stack outputs. Every stack's state
//! lives in the account's state bucket, whose name follows from the settings.
use crate::{
    ctx::Ctx,
    error::{Error, Result},
    process,
};
use aws_sdk_s3::{error::ProvideErrorMetadata, operation::get_object::GetObjectError};
use serde_json::{Map, Value};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::AsyncReadExt;

mod bucket;
pub(crate) mod generate;
mod stacks;
pub(crate) use stacks::{apply, bootstrap, destroy};

const VERSION: &str = "1.17.2";

pub(crate) fn is_supported_version(found: &str) -> bool {
    let mut parts = found.trim().split('.');
    let Some(major) = parts.next().and_then(|p| p.parse::<u32>().ok()) else {
        return false;
    };
    let Some(minor) = parts.next().and_then(|p| p.parse::<u32>().ok()) else {
        return false;
    };
    let Some(patch) = parts.next().and_then(|p| p.parse::<u32>().ok()) else {
        return false;
    };
    parts.next().is_none() && major == 1 && minor == 17 && patch >= 2
}
const MAX_STATE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stack {
    Bootstrap,
    Base,
    Env,
}

impl Stack {
    pub(crate) const ALL: [Self; 3] = [Self::Bootstrap, Self::Base, Self::Env];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Bootstrap => "bootstrap",
            Self::Base => "base",
            Self::Env => "env",
        }
    }

    pub(crate) fn dir(self, ctx: &Ctx) -> PathBuf {
        ctx.project_dir.join("infra").join(self.name())
    }

    fn state_key(self, ctx: &Ctx) -> String {
        match self {
            Self::Bootstrap => "bootstrap/terraform.tfstate".to_owned(),
            Self::Base => "base/terraform.tfstate".to_owned(),
            Self::Env => ctx.settings.env_state_key(),
        }
    }
}

pub(crate) async fn verify_version(terraform: &Path) -> Result<()> {
    let args = ["version", "-json"];
    let limit = Duration::from_secs(20);
    let stdout = process::capture(terraform.as_os_str(), &args, Path::new("."), limit).await?;
    let found = serde_json::from_slice::<Value>(&stdout)
        .ok()
        .and_then(|value| Some(value.get("terraform_version")?.as_str()?.to_owned()));
    if found.as_deref().is_some_and(is_supported_version) {
        return Ok(());
    }
    Err(Error::precondition_failed(format!(
        "Terraform >= {VERSION} (< 1.18.0) is required, found {}; install it (hashicorp/setup-terraform in CI) or pass --terraform",
        found
            .as_deref()
            .map_or("an unreadable version", crate::fallback::str_pass_through,)
    )))
}

/// Outputs of an applied stack, read from its state object. `None` when the
/// stack has never been applied, or the account was never bootstrapped.
pub(crate) async fn outputs(ctx: &Ctx, stack: Stack) -> Result<Option<Value>> {
    Ok(remote_state(ctx, stack)
        .await?
        .map(|state| state_outputs(&state)))
}

fn state_outputs(state: &Value) -> Value {
    let values = state
        .get("outputs")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, output)| Some((name.clone(), output.get("value")?.clone())))
        .collect::<Map<_, _>>();
    Value::Object(values)
}

async fn remote_state(ctx: &Ctx, stack: Stack) -> Result<Option<Value>> {
    let failed = |detail: String| Error::aws_failed("s3", "GetObject", detail);
    let request = ctx
        .s3
        .get_object()
        .bucket(ctx.settings.state_bucket())
        .key(stack.state_key(ctx))
        .expected_bucket_owner(&ctx.settings.settings.aws_account_id);
    let missing =
        |error: &GetObjectError| error.is_no_such_key() || error.code() == Some("NoSuchBucket");
    let object = match request.send().await {
        Ok(object) => object,
        Err(error) if error.as_service_error().is_some_and(missing) => return Ok(None),
        Err(error) => return Err(failed(error.to_string())),
    };
    let mut body = object.body.into_async_read().take(MAX_STATE_BYTES + 1);
    let mut bytes = Vec::new();
    body.read_to_end(&mut bytes)
        .await
        .map_err(|error| failed(error.to_string()))?;
    if u64::try_from(bytes.len()).map_or(true, |size| size > MAX_STATE_BYTES) {
        return Err(Error::state_failed(format!(
            "{} state exceeds the {MAX_STATE_BYTES}-byte limit",
            stack.name()
        )));
    }
    let state: Value = serde_json::from_slice(&bytes)
        .map_err(|error| Error::state_failed(format!("{} state: {error}", stack.name())))?;
    Ok(Some(state))
}

/// Outputs of a stack that must already be applied.
pub(crate) async fn required_outputs(ctx: &Ctx, stack: Stack) -> Result<Value> {
    outputs(ctx, stack).await?.ok_or_else(|| {
        Error::precondition_failed(format!(
            "the {} stack has not been applied in this account",
            stack.name()
        ))
    })
}

/// A string output, or a precondition failure naming it.
pub(crate) fn output_str<'a>(outputs: &'a Value, name: &str) -> Result<&'a str> {
    outputs
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::precondition_failed(format!("Terraform output `{name}` is missing")))
}

#[cfg(test)]
mod tests;
