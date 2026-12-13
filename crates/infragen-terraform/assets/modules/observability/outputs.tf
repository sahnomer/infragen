output "alarm_topic_arn" {
  value = aws_sns_topic.alarms.arn
}

output "prometheus_workspace_id" {
  value = try(aws_prometheus_workspace.this[0].id, null)
}
