variable "service" {
  description = "Service name; every resource the deploy role can touch starts with it."
  type        = string

  validation {
    condition     = can(regex("^[a-z][a-z0-9-]{1,18}[a-z0-9]$", var.service))
    error_message = "service must be 3-20 characters of lowercase letters, digits and hyphens, starting with a letter."
  }
}

variable "environment" {
  description = "Deployment environment and GitHub Environment name the deploy role trusts."
  type        = string

  validation {
    condition     = contains(["preview", "production"], var.environment)
    error_message = "environment must be preview or production."
  }
}

variable "aws_account_id" {
  description = "Account this environment deploys into. The provider refuses any other account."
  type        = string

  validation {
    condition     = can(regex("^[0-9]{12}$", var.aws_account_id))
    error_message = "aws_account_id must be 12 digits."
  }
}

variable "aws_region" {
  description = "Region for the state bucket and every service resource."
  type        = string
}

variable "github_repository" {
  description = "owner/repo whose GitHub Environment may assume the deploy role."
  type        = string

  validation {
    condition     = can(regex("^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$", var.github_repository))
    error_message = "github_repository must be owner/repo."
  }
}

variable "create_github_oidc_provider" {
  description = "Create the account's GitHub OIDC provider. Leave false when the account already has one (the Backstage bootstrap creates it)."
  type        = bool
  default     = false
}

variable "max_session_duration" {
  description = "Deploy role session limit in seconds."
  type        = number
  default     = 3600
}

variable "tags" {
  description = "Extra tags for every bootstrap resource."
  type        = map(string)
  default     = {}
}
