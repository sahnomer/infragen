# Publishes a layer's outputs as SSM parameters under <prefix>/<layer>/<key>. Downstream
# layers read them with data "aws_ssm_parameter"; see the cross-layer-wiring ADR for why
# this is preferred over terraform_remote_state.

resource "aws_ssm_parameter" "this" {
  for_each = var.values

  name           = "${var.prefix}/${each.key}"
  description    = "Published by the ${var.prefix} layer (managed by Terraform)"
  type           = "String"
  insecure_value = each.value
  tier           = "Standard"
  tags           = var.tags
}
