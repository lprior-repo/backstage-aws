# The seed bucket also holds on-demand database dumps, under `backups/`.
# Versioning keeps a replaced or deleted object recoverable for 30 days.
resource "aws_s3_bucket_versioning" "seed" {
  bucket = aws_s3_bucket.seed.id
  versioning_configuration {
    status = "Enabled"
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "seed" {
  bucket     = aws_s3_bucket.seed.id
  depends_on = [aws_s3_bucket_versioning.seed]
  rule {
    id     = "expire-replaced-objects"
    status = "Enabled"
    filter {}
    noncurrent_version_expiration {
      noncurrent_days = 30
    }
    abort_incomplete_multipart_upload {
      days_after_initiation = 7
    }
  }
  rule {
    id     = "expire-backup-dumps"
    status = "Enabled"
    filter {
      prefix = "backups/"
    }
    expiration {
      days = 90
    }
  }
  rule {
    id     = "expire-flow-logs"
    status = "Enabled"
    filter {
      prefix = "flow-logs/"
    }
    expiration {
      days = var.log_retention_days
    }
  }
}

# AWS RDS global CA bundle uploaded to the seed bucket so all db-admin Fargate
# tasks verify the RDS TLS certificate with PGSSLMODE=verify-full over the S3
# Gateway VPC Endpoint (no internet access required).
resource "aws_s3_object" "rds_ca_bundle" {
  bucket                 = aws_s3_bucket.seed.id
  key                    = "certs/aws-rds-global-bundle.pem"
  source                 = "${path.module}/../../app/certs/aws-rds-global-bundle.pem"
  source_hash            = filemd5("${path.module}/../../app/certs/aws-rds-global-bundle.pem")
  server_side_encryption = "aws:kms"
  kms_key_id             = aws_kms_key.app.arn
}

# `backstage-aws db dump` runs this task: `pg_dump` writes one database to a
# scratch volume and the second container uploads the file. The database is
# reachable only from inside the VPC, so this is also how a production copy
# leaves the account to become another account's seed.
resource "aws_ecs_task_definition" "db_admin_dump" {
  family                   = "${var.name}-db-admin-dump"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = "512"
  memory                   = "1024"
  execution_role_arn       = aws_iam_role.db_admin_execution.arn
  task_role_arn            = aws_iam_role.db_admin_task.arn
  volume { name = "dump" }
  volume { name = "certs" }
  container_definitions = jsonencode([
    {
      name             = "rds-ca"
      image            = "public.ecr.aws/aws-cli/aws-cli:2"
      essential        = false
      entryPoint       = ["/bin/sh", "-ec"]
      command          = ["aws s3 cp \"s3://${aws_s3_bucket.seed.id}/certs/aws-rds-global-bundle.pem\" /certs/rds-ca.pem"]
      mountPoints      = [{ sourceVolume = "certs", containerPath = "/certs", readOnly = false }]
      environment      = [{ name = "AWS_REGION", value = var.aws_region }]
      logConfiguration = { logDriver = "awslogs", options = { awslogs-group = aws_cloudwatch_log_group.db_admin.name, awslogs-region = var.aws_region, awslogs-stream-prefix = "rds-ca" } }
    },
    {
      name       = "dump"
      image      = "public.ecr.aws/docker/library/postgres:16"
      essential  = false
      dependsOn  = [{ containerName = "rds-ca", condition = "SUCCESS" }]
      entryPoint = ["/bin/sh", "-ec"]
      command    = ["pg_dump --format=custom --no-owner --no-acl --role=\"$APP_ROLE\" --dbname=\"$DB_NAME\" --file=/dump/database.dump"]
      mountPoints = [
        { sourceVolume = "dump", containerPath = "/dump", readOnly = false },
        { sourceVolume = "certs", containerPath = "/certs", readOnly = true }
      ]
      environment = [
        { name = "DB_NAME", value = "seed" },
        { name = "APP_ROLE", value = var.database_application_username },
        { name = "PGHOST", value = aws_db_instance.database.address },
        { name = "PGPORT", value = tostring(aws_db_instance.database.port) },
        { name = "PGUSER", value = "backstage_admin" },
        { name = "PGSSLMODE", value = "verify-full" },
        { name = "PGSSLROOTCERT", value = "/certs/rds-ca.pem" }
      ]
      secrets = [
        { name = "PGPASSWORD", valueFrom = "${aws_db_instance.database.master_user_secret[0].secret_arn}:password::" }
      ]
      logConfiguration = { logDriver = "awslogs", options = { awslogs-group = aws_cloudwatch_log_group.db_admin.name, awslogs-region = var.aws_region, awslogs-stream-prefix = "dump" } }
    },
    {
      name        = "upload"
      image       = "public.ecr.aws/aws-cli/aws-cli:2"
      essential   = true
      dependsOn   = [{ containerName = "dump", condition = "SUCCESS" }]
      entryPoint  = ["/bin/sh"]
      command     = ["-c", "aws s3 cp /dump/database.dump \"s3://${aws_s3_bucket.seed.id}/$BACKUP_KEY\""]
      mountPoints = [{ sourceVolume = "dump", containerPath = "/dump", readOnly = true }]
      environment = [
        { name = "AWS_REGION", value = var.aws_region },
        { name = "BACKUP_KEY", value = "backups/manual.dump" }
      ]
      logConfiguration = { logDriver = "awslogs", options = { awslogs-group = aws_cloudwatch_log_group.db_admin.name, awslogs-region = var.aws_region, awslogs-stream-prefix = "upload" } }
    }
  ])
}
