# Test harness only (never rendered into a service): points a stack's AWS
# provider at a local moto emulator. Copy into a stack as zz_moto_override.tf.
# State backend: use the stack's real S3 backend with AWS_ENDPOINT_URL set, or
# add a `terraform { backend "local" {} }` override for a quick local run.

provider "aws" {
  access_key                  = "test"
  secret_key                  = "test"
  skip_credentials_validation = true
  skip_metadata_api_check     = true
  s3_use_path_style           = true

  endpoints {
    apigateway     = "http://127.0.0.1:5055"
    apigatewayv2   = "http://127.0.0.1:5055"
    cloudwatch     = "http://127.0.0.1:5055"
    dynamodb       = "http://127.0.0.1:5055"
    events         = "http://127.0.0.1:5055"
    iam            = "http://127.0.0.1:5055"
    kms            = "http://127.0.0.1:5055"
    lambda         = "http://127.0.0.1:5055"
    logs           = "http://127.0.0.1:5055"
    s3             = "http://127.0.0.1:5055"
    scheduler      = "http://127.0.0.1:5055"
    sfn            = "http://127.0.0.1:5055"
    sns            = "http://127.0.0.1:5055"
    sqs            = "http://127.0.0.1:5055"
    sts            = "http://127.0.0.1:5055"
  }
}
