# Offline contract for the service stack (mocked AWS, no credentials).
mock_provider "aws" {
  source = "../mocks"
}

variables {
  service        = "orders"
  environment    = "preview"
  stage          = "pr-7"
  aws_account_id = "111111111111"
  aws_region     = "us-east-1"
}

run "pull_request_stage_is_isolated_and_disposable" {
  command = apply

  assert {
    condition     = output.function_name == "orders-pr-7-api"
    error_message = "functions are named <service>-<stage>-<function>"
  }

  assert {
    condition     = local.boundary_arn == "arn:aws:iam::111111111111:policy/orders-preview-boundary"
    error_message = "pr stages use the preview account boundary"
  }

  assert {
    condition     = output.data_protection == { point_in_time_recovery = false, deletion_protection = false }
    error_message = "ephemeral stages skip PITR and deletion protection so they can be destroyed"
  }

  assert {
    condition     = startswith(output.url, "https://")
    error_message = "the stage exposes an HTTPS endpoint"
  }

  assert {
    condition     = aws_cloudwatch_metric_alarm.api_5xx.alarm_name == "orders-pr-7-api-5xx"
    error_message = "the API alarms on 5xx responses"
  }
}

run "production_protects_its_data" {
  command = plan

  variables {
    environment    = "production"
    stage          = "production"
    aws_account_id = "222222222222"
  }

  assert {
    condition     = output.data_protection == { point_in_time_recovery = true, deletion_protection = true }
    error_message = "production keeps point-in-time recovery and deletion protection"
  }

  assert {
    condition     = local.boundary_arn == "arn:aws:iam::222222222222:policy/orders-production-boundary"
    error_message = "production uses its own account's boundary"
  }
}

run "unknown_stages_are_rejected" {
  command = plan

  variables {
    stage = "staging"
  }

  expect_failures = [var.stage]
}
