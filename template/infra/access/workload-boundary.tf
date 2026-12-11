# Owner-controlled workload permissions boundary. Owned by access/ so the
# account owner can create and evolve it without Day-2 self-lockout; bootstrap
# and base only reference it by name/ARN.
# Adoption for accounts provisioned before this stack existed: run
#   terraform import 'aws_iam_policy.workload_boundary' <policy-name>
# once in access/ so the live policy joins this state, then apply bootstrap,
# whose removed block forgets the old bootstrap-state entry without
# destroying it. Fresh accounts skip the import; the resource below creates
# the policy on the first access apply.
resource "aws_iam_policy" "workload_boundary" {
  name        = "${var.name}-workload-boundary"
  description = "Owner-controlled workload boundary for ${var.name}; never editable by the provisioner."
  policy = jsonencode(jsondecode(templatefile("${path.module}/policies/workload-boundary.json.tftpl", {
    partition  = data.aws_partition.current.partition
    region     = var.aws_region
    account_id = var.aws_account_id
    name       = var.name
    dns_suffix = data.aws_partition.current.dns_suffix
  })))
}
