# References the owner-controlled workload permissions boundary created by
# infra/access so bootstrap never creates or modifies its own boundary.
data "aws_iam_policy" "workload_boundary" {
  name = "${var.name}-workload-boundary"
}

# Accounts provisioned before the boundary moved to infra/access still hold
# aws_iam_policy.workload_boundary in their bootstrap state. The removed block
# forgets that entry without destroying the live policy; the data source above
# then resolves the same policy by name. Fresh accounts never hold the entry,
# so the block is a no-op for them.
removed {
  from = aws_iam_policy.workload_boundary
  lifecycle {
    destroy = false
  }
}

# The same-era bootstrap also created time_sleep.workload_boundary so the
# deploy role could attach a freshly created policy in the same apply. The
# boundary now exists before bootstrap runs (infra/access owns it), so the
# wait is gone; forget the stale entry the same way.
removed {
  from = time_sleep.workload_boundary
  lifecycle {
    destroy = false
  }
}
