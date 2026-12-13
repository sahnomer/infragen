resource "aws_ecr_repository" "service" {
  for_each = var.services

  name                 = "${var.name_prefix}/${each.key}"
  image_tag_mutability = "IMMUTABLE"
  force_delete         = false

  image_scanning_configuration {
    scan_on_push = true
  }

  encryption_configuration {
    encryption_type = local.kms.data == null ? "AES256" : "KMS"
    kms_key         = local.kms.data
  }
}

resource "aws_ecr_lifecycle_policy" "service" {
  for_each = aws_ecr_repository.service

  repository = each.value.name
  policy = jsonencode({
    rules = [{
      rulePriority = 1
      description  = "Keep the last 50 images"
      selection    = { tagStatus = "any", countType = "imageCountMoreThan", countNumber = 50 }
      action       = { type = "expire" }
    }]
  })
}

module "cluster" {
  source = "../../../modules/ecs-cluster"

  name               = var.name_prefix
  container_insights = var.container_insights
}

module "service" {
  for_each = var.services
  source   = "../../../modules/ecs-service"

  name           = each.key
  cluster_name   = module.cluster.name
  cluster_arn    = module.cluster.arn
  image          = "${aws_ecr_repository.service[each.key].repository_url}:${var.image_tag}"
  cpu            = each.value.cpu
  memory         = each.value.memory_mb
  port           = each.value.port
  run_as_service = each.value.kind != "batch"
  min_count      = each.value.min
  max_count      = each.value.max
  queue_name     = each.value.consumes == null ? null : local.data["queue_${each.value.consumes}_name"]

  vpc_id                    = local.network.vpc_id
  subnet_ids                = local.network.private_subnet_ids
  ingress_security_group_id = each.value.public ? lookup(local.edge, "alb_security_group_id", null) : null
  target_group_arn          = each.value.public ? lookup(local.edge, "target_group_${each.key}_arn", null) : null

  environment            = { for k, v in local.service_env[each.key] : k => v if !endswith(k, "_SECRET_ARN") }
  secrets                = { for db in each.value.databases : "DB_${local.env_key[db]}_CREDENTIALS" => local.data["db_${db}_secret_arn"] }
  secret_arns            = [for db in each.value.databases : local.data["db_${db}_secret_arn"]]
  kms_key_arns           = compact([local.kms.data])
  task_policy_statements = local.service_statements[each.key]

  log_retention_days = var.log_retention_days
  logs_kms_key_arn   = local.kms.logs
}

locals {
  workload_sg_key          = { for name in keys(var.services) : name => name }
  workload_security_groups = { for name, s in module.service : name => s.security_group_id }
  scheduled                = { for k, s in var.services : k => s if s.schedule != null }
}

# --- Scheduled jobs: EventBridge Scheduler runs the task definition ------------------------

data "aws_iam_policy_document" "scheduler_assume" {
  count = length(local.scheduled) > 0 ? 1 : 0

  statement {
    actions = ["sts:AssumeRole"]

    principals {
      type        = "Service"
      identifiers = ["scheduler.amazonaws.com"]
    }
  }
}

resource "aws_iam_role" "scheduler" {
  count = length(local.scheduled) > 0 ? 1 : 0

  name               = "${var.name_prefix}-scheduler"
  assume_role_policy = data.aws_iam_policy_document.scheduler_assume[0].json
}

data "aws_iam_policy_document" "scheduler" {
  count = length(local.scheduled) > 0 ? 1 : 0

  statement {
    actions   = ["ecs:RunTask"]
    resources = [for k in keys(local.scheduled) : module.service[k].task_definition_arn]
  }

  statement {
    actions   = ["iam:PassRole"]
    resources = flatten([for k in keys(local.scheduled) : [module.service[k].task_role_arn, module.service[k].execution_role_arn]])
  }
}

resource "aws_iam_role_policy" "scheduler" {
  count = length(local.scheduled) > 0 ? 1 : 0

  name   = "run-scheduled-tasks"
  role   = aws_iam_role.scheduler[0].id
  policy = data.aws_iam_policy_document.scheduler[0].json
}

resource "aws_scheduler_schedule" "job" {
  for_each = local.scheduled

  name                = "${var.name_prefix}-${each.key}"
  schedule_expression = each.value.schedule

  flexible_time_window {
    mode = "OFF"
  }

  target {
    arn      = module.cluster.arn
    role_arn = aws_iam_role.scheduler[0].arn

    ecs_parameters {
      task_definition_arn = module.service[each.key].task_definition_arn
      launch_type         = "FARGATE"

      network_configuration {
        subnets          = local.network.private_subnet_ids
        security_groups  = [module.service[each.key].security_group_id]
        assign_public_ip = false
      }
    }

    retry_policy {
      maximum_retry_attempts = 2
    }
  }
}

module "platform_outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/platform"
  values = merge(
    { ecs_cluster_name = module.cluster.name },
    { for k, r in aws_ecr_repository.service : "ecr_${k}_url" => r.repository_url },
  )
}
