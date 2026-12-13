output "plan_role_arns" {
  value = { for k, v in aws_iam_role.plan : k => v.arn }
}

output "apply_role_arns" {
  value = { for k, v in aws_iam_role.apply : k => v.arn }
}
