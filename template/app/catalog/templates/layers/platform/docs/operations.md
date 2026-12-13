# Operations

## First-time setup (once per account)

1. **GitHub Environments.** In the repository settings create `preview` and
   `production`. Add required reviewers to `production`. Deploy roles trust only
   `repo:${{ values.repoSlug }}:environment:<environment>`, so jobs outside
   those environments cannot assume them.
2. **Bootstrap each account** with short-lived administrator credentials:

   ```sh
   AWS_PROFILE=preview-admin make bootstrap ENVIRONMENT=preview APPROVE=yes
   AWS_PROFILE=production-admin make bootstrap ENVIRONMENT=production APPROVE=yes
   ```

   This creates the KMS-encrypted, versioned state bucket, the
   `${{ values.name }}-<environment>-boundary` permissions boundary and the
   `${{ values.name }}-<environment>-deploy` role. If the account has no
   GitHub OIDC provider yet, add `CREATE_GITHUB_OIDC_PROVIDER=true`.
3. **Merge to `main`.** The Deploy workflow builds once, deploys `preview`,
   smoke-tests it, then waits for `production` approval.

## Pull-request previews

Same-repository pull requests deploy `pr-<number>` into the preview account and
destroy it when the pull request closes. Fork pull requests are never deployed.

## Guardrails

- The deploy role can only manage resources named `${{ values.name }}-*`, and
  can only create IAM roles that carry the workload boundary.
- The boundary denies all IAM, Organizations and account changes from workload
  code.
- Every function serves traffic through the `live` alias, emits JSON logs with
  retention, traces with X-Ray, and alarms on errors, throttles and duration.
- Secrets belong in Secrets Manager under `${{ values.name }}/`; settings files
  hold only non-secret values.

## Removing a long-lived stage

```sh
make destroy ENVIRONMENT=preview STAGE=preview APPROVE=yes ALLOW_DESTROY=yes
```

Bootstrap resources (state bucket and KMS key) are protected with
`prevent_destroy` and must be removed deliberately by an account owner.
