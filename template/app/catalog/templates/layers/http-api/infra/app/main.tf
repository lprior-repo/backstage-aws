# HTTP API pattern: API Gateway HTTP API -> Lambda (live alias) -> DynamoDB.
# Built from serverless.tf modules; platform guardrails come from
# ../modules/function and platform.tf. The language skeleton supplies
# local.api_runtime in runtime.tf.

module "table" {
  source  = "terraform-aws-modules/dynamodb-table/aws"
  version = "5.5.3"

  name         = "${local.prefix}-items"
  hash_key     = "id"
  billing_mode = "PAY_PER_REQUEST"
  attributes   = [{ name = "id", type = "S" }]

  point_in_time_recovery_enabled = !local.ephemeral
  deletion_protection_enabled    = var.stage == "production"
}

module "api_function" {
  source = "../modules/function"

  name         = "${local.prefix}-api"
  description  = "HTTP API for ${var.service} (${var.stage})"
  runtime      = local.api_runtime.runtime
  handler      = local.api_runtime.handler
  package_path = "${var.artifacts_dir}/api.zip"
  memory_size  = local.api_runtime.memory_size
  timeout      = 10

  environment_variables = {
    TABLE_NAME = module.table.dynamodb_table_id
  }

  policy_statements = {
    items = {
      effect    = "Allow"
      actions   = ["dynamodb:GetItem", "dynamodb:PutItem", "dynamodb:DeleteItem"]
      resources = [module.table.dynamodb_table_arn]
    }
  }

  allowed_triggers = {
    http_api = {
      service    = "apigateway"
      source_arn = "${module.api.api_execution_arn}/*/*"
    }
  }

  permissions_boundary_arn = local.boundary_arn
  log_retention_days       = var.log_retention_days
  log_level                = var.log_level
  alarm_actions            = [module.alarms.topic_arn]
  tags                     = local.tags
}

module "api" {
  source  = "terraform-aws-modules/apigateway-v2/aws"
  version = "6.1.1"

  name          = local.prefix
  description   = "HTTP API for ${var.service} (${var.stage})"
  protocol_type = "HTTP"

  create_domain_name    = false
  create_domain_records = false
  create_certificate    = false

  stage_access_log_settings = {
    log_group_retention_in_days = var.log_retention_days
  }

  stage_default_route_settings = {
    detailed_metrics_enabled = true
    throttling_burst_limit   = var.throttling_burst_limit
    throttling_rate_limit    = var.throttling_rate_limit
  }

  routes = {
    "$default" = {
      integration = {
        uri                    = module.api_function.alias_arn
        payload_format_version = "2.0"
        timeout_milliseconds   = 12000
      }
    }
  }
}

resource "aws_cloudwatch_metric_alarm" "api_5xx" {
  alarm_name          = "${local.prefix}-api-5xx"
  alarm_description   = "${local.prefix} HTTP API is returning server errors."
  namespace           = "AWS/ApiGateway"
  metric_name         = "5xx"
  statistic           = "Sum"
  period              = 300
  evaluation_periods  = 1
  threshold           = 5
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
  dimensions          = { ApiId = module.api.api_id, Stage = "$default" }
  alarm_actions       = [module.alarms.topic_arn]
  ok_actions          = [module.alarms.topic_arn]
}

variable "throttling_burst_limit" {
  description = "API Gateway burst limit."
  type        = number
  default     = 100
}

variable "throttling_rate_limit" {
  description = "API Gateway steady-state requests per second."
  type        = number
  default     = 50
}
