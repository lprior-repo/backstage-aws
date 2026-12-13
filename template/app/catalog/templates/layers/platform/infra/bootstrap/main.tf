provider "aws" {
  region              = var.aws_region
  allowed_account_ids = [var.aws_account_id]

  default_tags {
    tags = local.tags
  }
}

data "aws_partition" "current" {}

locals {
  partition        = data.aws_partition.current.partition
  prefix           = "${var.service}-${var.environment}"
  state_bucket     = "${local.prefix}-tfstate-${var.aws_account_id}"
  deploy_role_name = "${local.prefix}-deploy"
  boundary_name    = "${local.prefix}-boundary"
  boundary_arn     = "arn:${local.partition}:iam::${var.aws_account_id}:policy/${local.boundary_name}"
  deploy_role_arn  = "arn:${local.partition}:iam::${var.aws_account_id}:role/${local.deploy_role_name}"
  github_subject   = "repo:${var.github_repository}:environment:${var.environment}"
  oidc_url         = "https://token.actions.githubusercontent.com"

  oidc_provider_arn = var.create_github_oidc_provider ? aws_iam_openid_connect_provider.github[0].arn : data.aws_iam_openid_connect_provider.github[0].arn

  policy_inputs = {
    partition       = local.partition
    region          = var.aws_region
    account_id      = var.aws_account_id
    service         = var.service
    state_bucket    = local.state_bucket
    state_key_arn   = aws_kms_key.state.arn
    boundary_arn    = local.boundary_arn
    deploy_role_arn = local.deploy_role_arn
  }

  tags = merge(var.tags, {
    Service     = var.service
    Environment = var.environment
    Repository  = var.github_repository
    ManagedBy   = "terraform"
    Stack       = "bootstrap"
  })
}

# --- GitHub OIDC -------------------------------------------------------------

resource "aws_iam_openid_connect_provider" "github" {
  count = var.create_github_oidc_provider ? 1 : 0

  url            = local.oidc_url
  client_id_list = ["sts.amazonaws.com"]
}

data "aws_iam_openid_connect_provider" "github" {
  count = var.create_github_oidc_provider ? 0 : 1

  url = local.oidc_url
}

# --- Terraform state -----------------------------------------------------------

resource "aws_kms_key" "state" {
  description             = "Terraform state for ${local.prefix}"
  enable_key_rotation     = true
  deletion_window_in_days = 30

  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_kms_alias" "state" {
  name          = "alias/${local.prefix}-tfstate"
  target_key_id = aws_kms_key.state.key_id
}

resource "aws_s3_bucket" "state" {
  bucket = local.state_bucket

  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_s3_bucket_ownership_controls" "state" {
  bucket = aws_s3_bucket.state.id

  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_public_access_block" "state" {
  bucket = aws_s3_bucket.state.id

  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_versioning" "state" {
  bucket = aws_s3_bucket.state.id

  versioning_configuration {
    status = "Enabled"
  }
}

resource "aws_s3_bucket_server_side_encryption_configuration" "state" {
  bucket = aws_s3_bucket.state.id

  rule {
    bucket_key_enabled = true

    apply_server_side_encryption_by_default {
      sse_algorithm     = "aws:kms"
      kms_master_key_id = aws_kms_key.state.arn
    }
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "state" {
  bucket = aws_s3_bucket.state.id

  rule {
    id     = "expire-old-state-versions"
    status = "Enabled"

    filter {}

    noncurrent_version_expiration {
      noncurrent_days = 90
    }

    abort_incomplete_multipart_upload {
      days_after_initiation = 7
    }
  }

  depends_on = [aws_s3_bucket_versioning.state]
}

resource "aws_s3_bucket_policy" "state" {
  bucket = aws_s3_bucket.state.id
  policy = jsonencode(jsondecode(templatefile("${path.module}/policies/state-bucket.json.tftpl", {
    bucket_arn = aws_s3_bucket.state.arn
  })))

  depends_on = [aws_s3_bucket_public_access_block.state]
}

# --- Workload permissions boundary --------------------------------------------

# Every role the service creates (Lambda, Step Functions, Scheduler) must carry
# this boundary; the deploy role cannot create or edit a role without it.
resource "aws_iam_policy" "boundary" {
  name        = local.boundary_name
  description = "Maximum permissions for ${local.prefix} workload roles"
  policy      = jsonencode(jsondecode(templatefile("${path.module}/policies/workload-boundary.json.tftpl", local.policy_inputs)))
}

# --- GitHub Actions deploy role ------------------------------------------------

resource "aws_iam_role" "deploy" {
  name                 = local.deploy_role_name
  description          = "GitHub Actions deploys for ${var.github_repository} (${var.environment})"
  max_session_duration = var.max_session_duration
  assume_role_policy = jsonencode(jsondecode(templatefile("${path.module}/policies/deploy-trust.json.tftpl", {
    oidc_provider_arn = local.oidc_provider_arn
    subjects          = [local.github_subject]
  })))
}

resource "aws_iam_policy" "deploy_state" {
  name        = "${local.prefix}-deploy-state"
  description = "Terraform state access for ${local.deploy_role_name}"
  policy      = jsonencode(jsondecode(templatefile("${path.module}/policies/deploy-state.json.tftpl", local.policy_inputs)))
}

resource "aws_iam_policy" "deploy_services" {
  name        = "${local.prefix}-deploy-services"
  description = "Serverless resources named ${var.service}-* for ${local.deploy_role_name}"
  policy      = jsonencode(jsondecode(templatefile("${path.module}/policies/deploy-services.json.tftpl", local.policy_inputs)))
}

resource "aws_iam_role_policy_attachment" "deploy" {
  for_each = {
    state    = aws_iam_policy.deploy_state.arn
    services = aws_iam_policy.deploy_services.arn
  }

  role       = aws_iam_role.deploy.name
  policy_arn = each.value
}
