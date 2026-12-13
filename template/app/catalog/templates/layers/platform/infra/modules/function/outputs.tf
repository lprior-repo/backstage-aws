output "function_name" {
  description = "Function name."
  value       = module.lambda.lambda_function_name
}

output "function_arn" {
  description = "Unqualified function ARN."
  value       = module.lambda.lambda_function_arn
}

output "version" {
  description = "Version published by this deploy."
  value       = module.lambda.lambda_function_version
}

output "alias_name" {
  description = "Alias every trigger invokes."
  value       = module.live.lambda_alias_name
}

output "alias_arn" {
  description = "Qualified ARN of the live alias."
  value       = module.live.lambda_alias_arn
}

output "alias_invoke_arn" {
  description = "Invoke ARN of the live alias, for API Gateway integrations."
  value       = module.live.lambda_alias_invoke_arn
}

output "role_name" {
  description = "Execution role name."
  value       = module.lambda.lambda_role_name
}

output "role_arn" {
  description = "Execution role ARN."
  value       = module.lambda.lambda_role_arn
}

output "log_group_name" {
  description = "CloudWatch log group."
  value       = module.lambda.lambda_cloudwatch_log_group_name
}

output "alarm_names" {
  description = "Alarms created for the function."
  value       = [aws_cloudwatch_metric_alarm.errors.alarm_name, aws_cloudwatch_metric_alarm.throttles.alarm_name, aws_cloudwatch_metric_alarm.duration.alarm_name]
}
