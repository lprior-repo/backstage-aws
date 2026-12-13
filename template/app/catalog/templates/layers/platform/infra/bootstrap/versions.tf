terraform {
  required_version = ">= 1.10.0"

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = ">= 6.67, < 7.0"
    }
  }

  # Partial configuration: scripts/bootstrap.sh applies this stack with local
  # state first, then migrates it into the bucket the stack itself creates.
  backend "s3" {}
}
