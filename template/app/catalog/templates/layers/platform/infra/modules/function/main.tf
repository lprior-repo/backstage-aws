# Platform-standard Lambda: built on terraform-aws-modules/lambda (serverless.tf)
# with the guardrails every service gets for free -- Graviton, X-Ray, JSON logs
# with retention, a permissions boundary, a versioned `live` alias that all
# triggers point at, and error/throttle/duration alarms.
module "lambda" {
  source  = "terraform-aws-modules/lambda/aws"
  version = "8.13.4"

  function_name = var.name
  description   = var.description
  runtime       = var.runtime
  handler       = var.handler
  architectures = [var.architecture]
  memory_size   = var.memory_size
  timeout       = var.timeout

  reserved_concurrent_executions = var.reserved_concurrent_executions
  environment_variables          = var.environment_variables

  # CI builds the artifact once (`make package`); Terraform only uploads it.
  create_package         = false
  local_existing_package = var.package_path
  publish                = true

  tracing_mode          = "Active"
  attach_tracing_policy = true

  logging_log_format                = "JSON"
  logging_application_log_level     = var.log_level
  logging_system_log_level          = "WARN"
  cloudwatch_logs_retention_in_days = var.log_retention_days

  role_permissions_boundary = var.permissions_boundary_arn
  attach_policy_statements  = length(var.policy_statements) > 0
  policy_statements         = var.policy_statements

  # Triggers attach to the alias below, never to $LATEST.
  create_current_version_allowed_triggers   = false
  create_unqualified_alias_allowed_triggers = false

  tags = var.tags
}

module "live" {
  source  = "terraform-aws-modules/lambda/aws//modules/alias"
  version = "8.13.4"

  name             = "live"
  description      = "Traffic-serving alias; moves on every deploy."
  function_name    = module.lambda.lambda_function_name
  function_version = module.lambda.lambda_function_version

  create_version_allowed_triggers = false
  allowed_triggers                = var.allowed_triggers
  event_source_mapping            = var.event_source_mapping
}

resource "aws_cloudwatch_metric_alarm" "errors" {
  alarm_name          = "${var.name}-errors"
  alarm_description   = "${var.name} returned errors."
  namespace           = "AWS/Lambda"
  metric_name         = "Errors"
  statistic           = "Sum"
  period              = 300
  evaluation_periods  = 1
  threshold           = 1
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
  dimensions          = { FunctionName = module.lambda.lambda_function_name }
  alarm_actions       = var.alarm_actions
  ok_actions          = var.alarm_actions
  tags                = var.tags
}

resource "aws_cloudwatch_metric_alarm" "throttles" {
  alarm_name          = "${var.name}-throttles"
  alarm_description   = "${var.name} is being throttled."
  namespace           = "AWS/Lambda"
  metric_name         = "Throttles"
  statistic           = "Sum"
  period              = 300
  evaluation_periods  = 1
  threshold           = 1
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
  dimensions          = { FunctionName = module.lambda.lambda_function_name }
  alarm_actions       = var.alarm_actions
  ok_actions          = var.alarm_actions
  tags                = var.tags
}

resource "aws_cloudwatch_metric_alarm" "duration" {
  alarm_name          = "${var.name}-duration"
  alarm_description   = "${var.name} is running close to its ${var.timeout}s timeout."
  namespace           = "AWS/Lambda"
  metric_name         = "Duration"
  extended_statistic  = "p99"
  period              = 300
  evaluation_periods  = 3
  threshold           = var.timeout * 1000 * 0.8
  comparison_operator = "GreaterThanThreshold"
  treat_missing_data  = "notBreaching"
  dimensions          = { FunctionName = module.lambda.lambda_function_name }
  alarm_actions       = var.alarm_actions
  ok_actions          = var.alarm_actions
  tags                = var.tags
}
