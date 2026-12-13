# Golden-path templates

Backstage Software Templates that create a complete, deployable serverless
service: code, Terraform, GitHub Actions pipelines and the AWS OIDC deploy role.
They live in `template/app/catalog/templates/` and are registered in the
catalog by `all.yaml` (Template kind is allowed in `app-config*.yaml`).

| Template | Creates |
|---|---|
| `rust-lambda-http-api` | Rust (arm64) Lambda behind an API Gateway HTTP API with a DynamoDB table, OpenAPI definition and smoke test |

## How a template is assembled

Each template is a list of `fetch:template` layers rendered over one another:

| Layer | Provides |
|---|---|
| `layers/platform` | Pipelines (CI, PR previews, main -> preview -> production), `infra/bootstrap` (state bucket, KMS, permissions boundary, GitHub OIDC deploy role), the hardened `infra/modules/function` wrapper over [terraform-aws-modules/lambda](https://serverless.tf), Make targets, TechDocs, `catalog-info.yaml` |
| `layers/<pattern>` | Pattern infrastructure, e.g. `http-api` (API Gateway v2, DynamoDB, alarms, OpenAPI, smoke test) |
| `layers/<language>` | Toolchain pin, build targets, CI toolchain action |
| `skeletons/<name>` | Service code and the language runtime settings |

New templates reuse layers; add a skeleton and a template YAML, then list it in `all.yaml`.

## Platform guarantees

- **OIDC only.** The deploy role trusts exactly `repo:<owner>/<repo>:environment:<environment>`; no long-lived keys.
- **Bounded roles.** The deploy role manages only `<service>-*` resources and can create IAM roles only with the workload permissions boundary attached; the boundary denies IAM/Organizations changes.
- **Separate accounts** for preview and production; pull requests get an ephemeral `pr-N` stack that is destroyed on close; forks never deploy.
- Graviton, X-Ray, JSON logs with retention, a `live` alias, and error/throttle/duration/5xx alarms on every service.

## Verification

```sh
cd template/app
CI=true yarn workspace backend backstage-cli package test      # renders every template with the real scaffolder
bash catalog/templates/scripts/test-golden-paths.sh            # + Rust lint/tests/arm64 package, Terraform, actionlint, shellcheck
```

Not covered offline: real AWS applies, a live GitHub Actions run, and the
`publish:github` / `catalog:register` steps (the scaffolder skips them in dry-run).
