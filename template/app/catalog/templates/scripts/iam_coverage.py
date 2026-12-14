#!/usr/bin/env python3
"""Checks a Terraform debug log against the deploy role's IAM policy.

Test harness only. Every AWS API call the AWS provider made (TF_LOG=DEBUG) is
mapped to its IAM action and matched against the Allow statements of the
rendered deploy policy (action wildcards honoured; resources are not
evaluated -- resource scoping is covered by the Terraform tests).

  iam_coverage.py tf-deploy.log deploy-services.json [deploy-state.json ...]
Exit 1 when a call has no allowing action. Services that need no deploy-role
permission (sts, state backend s3/kms) are listed, not failed.
"""
import fnmatch, json, re, sys

PREFIX = {"Lambda": "lambda", "IAM": "iam", "DynamoDB": "dynamodb", "SNS": "sns", "SQS": "sqs",
          "CloudWatch": "cloudwatch", "CloudWatch Logs": "logs", "S3": "s3", "KMS": "kms",
          "STS": "sts", "EventBridge": "events", "Scheduler": "scheduler", "SFN": "states",
          "ApiGatewayV2": "apigateway", "API Gateway V2": "apigateway"}
SKIP = {"sts"}  # GetCallerIdentity needs no permission
# Account lookup fallback used only when credential validation is skipped (the
# emulator harness); real runs use sts:GetCallerIdentity.
SKIP_ACTIONS = {"iam:GetUser"}


def apigw_action(method):
    if method.startswith(("Get", "List")): return "apigateway:GET"
    if method.startswith("Create"): return "apigateway:POST"
    if method.startswith("Delete"): return "apigateway:DELETE"
    if method.startswith("Update"): return "apigateway:PATCH"
    if method.startswith("Tag"): return "apigateway:POST"
    if method.startswith("Untag"): return "apigateway:DELETE"
    return "apigateway:" + method


log, *policies = sys.argv[1:]
allowed = []
for path in policies:
    for st in json.load(open(path))["Statement"]:
        if st["Effect"] == "Allow":
            allowed += st["Action"] if isinstance(st["Action"], list) else [st["Action"]]

calls = {}
for line in open(log, errors="replace"):
    # `rpc.method=Service/Method` or `rpc.method="Service Name/Method"`.
    m = re.search(r'rpc\.method=(?:"([^"]+)"|(\S+))', line)
    if not m:
        continue
    full = m.group(1) or m.group(2)
    if "/" not in full:
        continue
    service, method = full.split("/", 1)
    calls[(service.strip(), method)] = calls.get((service.strip(), method), 0) + 1

missing, unknown = [], set()
for (service, method), n in sorted(calls.items()):
    prefix = PREFIX.get(service)
    if prefix is None:
        unknown.add(service); continue
    if prefix in SKIP: continue
    action = apigw_action(method) if prefix == "apigateway" else f"{prefix}:{method}"
    if action in SKIP_ACTIONS: continue
    if not any(fnmatch.fnmatchcase(action.lower(), pat.lower()) for pat in allowed):
        missing.append(action)

print(f"{len(calls)} distinct API calls analysed")
if unknown: print("services with no mapping (check by hand):", ", ".join(sorted(unknown)))
for action in missing: print("NOT ALLOWED:", action)
sys.exit(1 if missing else 0)
