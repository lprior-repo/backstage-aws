# Offline contract for the account bootstrap: no AWS credentials needed.
mock_provider "aws" {
  source = "../mocks"
}

variables {
  service           = "orders"
  environment       = "preview"
  aws_account_id    = "123456789012"
  aws_region        = "us-east-1"
  github_repository = "example-org/orders"
}

run "deploy_role_trusts_only_the_exact_github_environment" {
  command = apply

  assert {
    condition     = aws_iam_role.deploy.name == "orders-preview-deploy"
    error_message = "deploy role must be named <service>-<environment>-deploy"
  }

  assert {
    condition     = jsondecode(aws_iam_role.deploy.assume_role_policy).Statement[0].Condition.StringEquals["token.actions.githubusercontent.com:sub"] == ["repo:example-org/orders:environment:preview"]
    error_message = "trust must bind repo:<owner>/<repo>:environment:<environment>, never a wildcard"
  }

  assert {
    condition     = jsondecode(aws_iam_role.deploy.assume_role_policy).Statement[0].Condition.StringEquals["token.actions.githubusercontent.com:aud"] == "sts.amazonaws.com"
    error_message = "trust must pin the STS audience"
  }

  assert {
    condition     = output.github_subject == "repo:example-org/orders:environment:preview"
    error_message = "github_subject output must match the trust policy"
  }

  assert {
    condition     = length(aws_iam_openid_connect_provider.github) == 0
    error_message = "the shared account OIDC provider is reused by default"
  }
}

run "state_is_versioned_encrypted_and_private" {
  command = apply

  assert {
    condition     = aws_s3_bucket.state.bucket == "orders-preview-tfstate-123456789012"
    error_message = "state bucket name must be <service>-<environment>-tfstate-<account>"
  }

  assert {
    condition     = aws_s3_bucket_versioning.state.versioning_configuration[0].status == "Enabled"
    error_message = "state bucket must be versioned"
  }

  assert {
    condition     = one([for rule in aws_s3_bucket_server_side_encryption_configuration.state.rule : one(rule.apply_server_side_encryption_by_default).sse_algorithm]) == "aws:kms"
    error_message = "state must be KMS encrypted"
  }

  assert {
    condition     = aws_s3_bucket_public_access_block.state.restrict_public_buckets && aws_s3_bucket_public_access_block.state.block_public_policy
    error_message = "state bucket must block public access"
  }

  assert {
    condition     = aws_kms_key.state.enable_key_rotation
    error_message = "state key must rotate"
  }
}

run "deploy_permissions_are_scoped_to_the_service_prefix" {
  command = apply

  assert {
    condition     = alltrue([for policy in [aws_iam_policy.deploy_services, aws_iam_policy.deploy_state, aws_iam_policy.boundary] : length(policy.policy) <= 6144])
    error_message = "managed policies must stay under the 6,144-character IAM limit"
  }

  assert {
    condition = alltrue([
      for statement in jsondecode(aws_iam_policy.deploy_services.policy).Statement :
      statement.Effect == "Deny" || statement.Resource == "*" || alltrue([
        for resource in flatten([statement.Resource]) :
        strcontains(resource, "orders-") || strcontains(resource, ":apigateway:") || strcontains(resource, ":iam::aws:policy/") || strcontains(resource, ":event-source-mapping:")
      ])
    ])
    error_message = "every scoped deploy statement must name orders-* resources"
  }

  assert {
    condition = anytrue([
      for statement in jsondecode(aws_iam_policy.deploy_services.policy).Statement :
      statement.Effect == "Deny" && contains(flatten([statement.Resource]), "arn:aws:iam::123456789012:policy/orders-*-deploy-*")
    ])
    error_message = "the deploy role must be denied edits to its own policies"
  }

  assert {
    condition = alltrue([
      for statement in jsondecode(aws_iam_policy.deploy_services.policy).Statement :
      statement.Effect == "Deny" || statement.Resource != "*" || alltrue([
        for action in flatten([statement.Action]) : !endswith(action, ":*")
      ])
    ])
    error_message = "service wildcards (service:*) are only allowed on prefixed resources"
  }

  assert {
    condition = contains([
      for statement in jsondecode(aws_iam_policy.deploy_services.policy).Statement : statement.Sid
      if statement.Effect == "Allow" && contains(flatten([statement.Action]), "iam:CreateRole")
      ], "CreateBoundedServiceRoles") && length([
      for statement in jsondecode(aws_iam_policy.deploy_services.policy).Statement : statement
      if statement.Effect == "Allow" && contains(flatten([statement.Action]), "iam:CreateRole") && try(statement.Condition.StringEquals["iam:PermissionsBoundary"], "") != "arn:aws:iam::123456789012:policy/orders-preview-boundary"
    ]) == 0
    error_message = "roles may only be created with the workload boundary attached"
  }

  assert {
    condition     = contains([for statement in jsondecode(aws_iam_policy.deploy_services.policy).Statement : statement.Sid if statement.Effect == "Deny"], "ProtectPlatformControls")
    error_message = "the deploy role must not be able to edit itself or the boundary"
  }

  assert {
    condition     = contains([for statement in jsondecode(aws_iam_policy.boundary.policy).Statement : statement.Sid if statement.Effect == "Deny"], "NoIdentityOrAccountChanges")
    error_message = "workload boundary must deny IAM changes"
  }

  assert {
    condition = anytrue([
      for statement in jsondecode(aws_iam_policy.boundary.policy).Statement :
      statement.Effect == "Deny" && contains(flatten([statement.Resource]), "arn:aws:s3:::orders-preview-tfstate-123456789012/*") && contains(flatten([statement.Action]), "s3:*")
    ])
    error_message = "workload code must never read or write Terraform state (the state bucket also matches <service>-*)"
  }
}

run "an_account_without_a_github_provider_can_create_one" {
  command = plan

  variables {
    create_github_oidc_provider = true
  }

  assert {
    condition     = length(aws_iam_openid_connect_provider.github) == 1 && aws_iam_openid_connect_provider.github[0].client_id_list == toset(["sts.amazonaws.com"])
    error_message = "the provider must be created with the STS audience when requested"
  }
}

run "invalid_inputs_are_rejected" {
  command = plan

  variables {
    service           = "Orders_Service_Name_Too_Long"
    environment       = "staging"
    github_repository = "not-a-repo"
  }

  expect_failures = [
    var.service,
    var.environment,
    var.github_repository,
  ]
}
