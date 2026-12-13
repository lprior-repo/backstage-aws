output "deploy_role_arn" {
  description = "Role GitHub Actions assumes through OIDC."
  value       = aws_iam_role.deploy.arn
}

output "github_subject" {
  description = "Exact OIDC subject the deploy role trusts."
  value       = local.github_subject
}

output "state_bucket" {
  description = "Versioned, KMS-encrypted Terraform state bucket."
  value       = aws_s3_bucket.state.bucket
}

output "state_kms_key_arn" {
  description = "KMS key that encrypts Terraform state."
  value       = aws_kms_key.state.arn
}

output "permissions_boundary_arn" {
  description = "Boundary every workload role must carry."
  value       = aws_iam_policy.boundary.arn
}
