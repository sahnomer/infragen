module "queue" {
  for_each = var.queues
  source   = "../../../modules/sqs-queue"

  name                       = "${var.name_prefix}-${each.key}"
  visibility_timeout_seconds = each.value.visibility_timeout_seconds
  max_receive_count          = each.value.max_receive_count
  kms_key_arn                = local.kms.data
}

module "queue_outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/data"
  values = merge([
    for k, q in module.queue : {
      "queue_${k}_arn"  = q.arn
      "queue_${k}_url"  = q.url
      "queue_${k}_name" = q.name
    }
  ]...)
}
