# Platform contract shared by every golden-path service. Template-specific
# resources live in main.tf; do not rename these inputs -- the shared Makefile
# and workflows pass them.

provider "aws" {
  region              = var.aws_region
  allowed_account_ids = [var.aws_account_id]

  default_tags {
    tags = local.tags
  }
}

variable "service" {
  description = "Service name (prefix of every resource)."
  type        = string

  validation {
    condition     = can(regex("^[a-z][a-z0-9-]{1,18}[a-z0-9]$", var.service))
    error_message = "service must be 3-20 characters of lowercase letters, digits and hyphens."
  }
}

variable "environment" {
  description = "Account-level environment: preview or production."
  type        = string

  validation {
    condition     = contains(["preview", "production"], var.environment)
    error_message = "environment must be preview or production."
  }
}

variable "stage" {
  description = "Deployment inside the environment: preview, production, or an ephemeral pr-<number>."
  type        = string

  validation {
    condition     = can(regex("^(preview|production|pr-[0-9]{1,6})$", var.stage))
    error_message = "stage must be preview, production or pr-<number>."
  }
}

variable "aws_account_id" {
  description = "Account this environment deploys into."
  type        = string

  validation {
    condition     = can(regex("^[0-9]{12}$", var.aws_account_id))
    error_message = "aws_account_id must be 12 digits."
  }
}

variable "aws_region" {
  description = "Deployment region."
  type        = string
}

variable "owner" {
  description = "Owning team (Backstage group), recorded as a tag."
  type        = string
  default     = "unowned"
}

variable "log_retention_days" {
  description = "CloudWatch Logs retention for every log group."
  type        = number
  default     = 30
}

variable "log_level" {
  description = "Application log level."
  type        = string
  default     = "INFO"
}

variable "alarm_email" {
  description = "Optional address subscribed to the service alarm topic (confirmation required)."
  type        = string
  default     = ""
}

variable "artifacts_dir" {
  description = "Directory holding the zips `make package` builds."
  type        = string
  default     = "../../dist"
}

data "aws_partition" "current" {}

locals {
  prefix       = "${var.service}-${var.stage}"
  ephemeral    = startswith(var.stage, "pr-")
  boundary_arn = "arn:${data.aws_partition.current.partition}:iam::${var.aws_account_id}:policy/${var.service}-${var.environment}-boundary"

  tags = {
    Service     = var.service
    Environment = var.environment
    Stage       = var.stage
    Owner       = var.owner
    ManagedBy   = "terraform"
  }
}

module "alarms" {
  source  = "terraform-aws-modules/sns/aws"
  version = "7.2.0"

  name = "${local.prefix}-alarms"

  subscriptions = var.alarm_email == "" ? {} : {
    email = {
      protocol = "email"
      endpoint = var.alarm_email
    }
  }
}
