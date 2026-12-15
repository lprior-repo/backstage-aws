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

## Who can use them, and what the portal needs

- **Access.** The portal's permission policy lets only `group:default/platform-operators` create scaffolder tasks. Operators may run only the actions in `OPERATOR_ACTIONS` (`packages/backend/src/modules/permissions.ts`): `fetch:template`, `publish:github`, `github:environment:create`, `catalog:register`. Opening templates to all developers is a policy decision; change `taskCreatePermission` handling deliberately and keep the action allowlist.
- **GitHub integration.** Add `integrations.github` (a token or GitHub App allowed to create repositories and environments in the target organization) to the portal's configuration. It is not set by default.
- **First push fails.** The new repository's first push to `main` starts the Deploy workflow before any AWS role exists, so that first run fails at "assume role". Run `make bootstrap` for each account, then re-run the workflow.
- **Trust boundary.** Anyone who can open a same-repository pull request can run code in the `preview` GitHub Environment and assume the preview deploy role (limited to `<service>-*` resources and the permissions boundary). Keep the preview account non-production and restrict `production` to `main` (the template does this) with required reviewers.

## Verification

```sh
cd template/app
CI=true yarn workspace backend backstage-cli package test      # renders every template with the real scaffolder
bash catalog/templates/scripts/test-golden-paths.sh            # + Rust lint/tests/arm64 package, Terraform, actionlint, shellcheck
bash catalog/templates/scripts/test-aws-emulated.sh <rendered-repo> <dir-with-api.zip>   # bootstrap, deploy, destroy against moto + IAM action coverage (emulator, not real AWS)
```

Not covered offline: real AWS applies, a live GitHub Actions run, and the
`publish:github` / `catalog:register` steps (the scaffolder skips them in dry-run).
