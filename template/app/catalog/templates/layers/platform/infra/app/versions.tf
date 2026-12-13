terraform {
  required_version = ">= 1.10.0"

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = ">= 6.67, < 7.0"
    }
  }

  # `make deploy` supplies bucket, key (app/<stage>.tfstate), region and
  # use_lockfile from deploy/<environment>.env.
  backend "s3" {}
}
