output "url" {
  description = "Base URL of the HTTP API."
  value       = module.api.api_endpoint
}

output "function_name" {
  description = "API function."
  value       = module.api_function.function_name
}

output "function_alias_arn" {
  description = "Alias API Gateway invokes."
  value       = module.api_function.alias_arn
}

output "table_name" {
  description = "DynamoDB table."
  value       = module.table.dynamodb_table_id
}

output "data_protection" {
  description = "Recovery settings applied to this stage's data."
  value = {
    point_in_time_recovery = !local.ephemeral
    deletion_protection    = var.stage == "production"
  }
}
