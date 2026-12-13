# Customer managed keys published by the security-baseline layer (none when the
# encryption decision chose AWS managed keys).
data "aws_ssm_parameter" "kms" {
  for_each = toset(var.cmk_purposes)

  name = "${var.ssm_prefix}/security-baseline/kms_${each.key}_key_arn"
}

locals {
  kms = {
    data   = try(data.aws_ssm_parameter.kms["data"].insecure_value, null)
    logs   = try(data.aws_ssm_parameter.kms["logs"].insecure_value, null)
    backup = try(data.aws_ssm_parameter.kms["backup"].insecure_value, null)
  }
}
