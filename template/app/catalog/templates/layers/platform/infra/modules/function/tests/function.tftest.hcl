# Offline contract for the platform Lambda module.
mock_provider "aws" {
  source = "../../mocks"
}

variables {
  name                     = "orders-preview-api"
  runtime                  = "provided.al2023"
  package_path             = "missing-in-tests.zip"
  permissions_boundary_arn = "arn:aws:iam::123456789012:policy/orders-preview-boundary"
  timeout                  = 10
  alarm_actions            = ["arn:aws:sns:us-east-1:123456789012:orders-preview-alarms"]
}

run "platform_guardrails_are_on_by_default" {
  command = apply

  assert {
    condition     = output.function_name == "orders-preview-api"
    error_message = "function name must pass through unchanged"
  }

  assert {
    condition     = output.alias_name == "live"
    error_message = "every function serves traffic through the live alias"
  }

  assert {
    condition     = output.alarm_names == ["orders-preview-api-errors", "orders-preview-api-throttles", "orders-preview-api-duration"]
    error_message = "errors, throttles and duration alarms are mandatory"
  }

  assert {
    condition     = aws_cloudwatch_metric_alarm.duration.threshold == 8000
    error_message = "duration alarm fires at 80% of the timeout"
  }

  assert {
    condition     = aws_cloudwatch_metric_alarm.errors.alarm_actions == toset(["arn:aws:sns:us-east-1:123456789012:orders-preview-alarms"])
    error_message = "alarms notify the service topic"
  }
}

run "unsupported_runtimes_and_missing_boundaries_are_rejected" {
  command = plan

  variables {
    runtime                  = "go1.x"
    architecture             = "sparc"
    permissions_boundary_arn = "arn:aws:iam::aws:policy/AdministratorAccess"
    log_level                = "LOUD"
  }

  expect_failures = [
    var.runtime,
    var.architecture,
    var.permissions_boundary_arn,
    var.log_level,
  ]
}
