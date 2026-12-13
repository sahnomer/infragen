# Network facts published by the network layer.
data "aws_ssm_parameter" "network" {
  for_each = toset(["vpc_id", "vpc_cidr_block", "public_subnet_ids", "private_subnet_ids", "database_subnet_ids", "database_subnet_group_name"])

  name = "${var.ssm_prefix}/network/${each.key}"
}

locals {
  network = {
    vpc_id                     = data.aws_ssm_parameter.network["vpc_id"].insecure_value
    vpc_cidr_block             = data.aws_ssm_parameter.network["vpc_cidr_block"].insecure_value
    public_subnet_ids          = split(",", data.aws_ssm_parameter.network["public_subnet_ids"].insecure_value)
    private_subnet_ids         = split(",", data.aws_ssm_parameter.network["private_subnet_ids"].insecure_value)
    database_subnet_ids        = split(",", data.aws_ssm_parameter.network["database_subnet_ids"].insecure_value)
    database_subnet_group_name = data.aws_ssm_parameter.network["database_subnet_group_name"].insecure_value
  }
}
