output "arn" {
  value = aws_sqs_queue.this.arn
}

output "url" {
  value = aws_sqs_queue.this.id
}

output "name" {
  value = aws_sqs_queue.this.name
}

output "dlq_name" {
  value = aws_sqs_queue.dlq.name
}
