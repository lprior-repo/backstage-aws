# Publish non-secret base stack outputs to SSM Parameter Store (Standard tier =
# free) so env/ stacks and operators can consume them without reading
# base/terraform.tfstate directly.
locals {
  ssm_base_outputs = {
    vpc_id                          = aws_vpc.main.id
    application_subnet_ids          = jsonencode(aws_subnet.application[*].id)
    application_security_group_id   = aws_security_group.app.id
    listener_arn                    = local.listener_arn
    load_balancer_dns_name          = aws_lb.main.dns_name
    url_scheme                      = local.domain_enabled ? "https" : "http"
    ecs_cluster_arn                 = aws_ecs_cluster.main.arn
    ecs_cluster_name                = aws_ecs_cluster.main.name
    ecr_repository_url              = aws_ecr_repository.portal.repository_url
    kms_key_arn                     = aws_kms_key.app.arn
    database_endpoint               = aws_db_instance.database.address
    database_application_secret_arn = aws_secretsmanager_secret.app_db.arn
    session_secret_arn              = aws_secretsmanager_secret.session.arn
    identity_secret_arn             = aws_secretsmanager_secret.identity.arn
    application_execution_role_arn  = aws_iam_role.application_execution.arn
    application_task_role_arn       = aws_iam_role.application_task.arn
  }
}

resource "aws_ssm_parameter" "base_outputs" {
  for_each = local.ssm_base_outputs
  name     = "/backstage/${var.name}/base/${each.key}"
  type     = "String"
  value    = each.value
}
