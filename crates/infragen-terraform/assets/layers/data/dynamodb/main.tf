resource "aws_dynamodb_table" "this" {
  for_each = toset(var.dynamodb_tables)

  name                        = "${var.name_prefix}-${each.key}"
  billing_mode                = "PAY_PER_REQUEST"
  hash_key                    = "pk"
  range_key                   = "sk"
  deletion_protection_enabled = var.deletion_protection

  attribute {
    name = "pk"
    type = "S"
  }

  attribute {
    name = "sk"
    type = "S"
  }

  point_in_time_recovery {
    enabled = true
  }

  server_side_encryption {
    enabled     = true
    kms_key_arn = local.kms.data
  }

  tags = { Backup = "true" }
}

module "dynamodb_outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/data"
  values = merge([
    for k, t in aws_dynamodb_table.this : {
      "table_${k}_name" = t.name
      "table_${k}_arn"  = t.arn
    }
  ]...)
}
