output "api_id" {
  value = local.http ? aws_apigatewayv2_api.this[0].id : aws_api_gateway_rest_api.this[0].id
}

output "execution_arn" {
  value = local.http ? aws_apigatewayv2_api.this[0].execution_arn : aws_api_gateway_rest_api.this[0].execution_arn
}

output "endpoint" {
  value = local.http ? aws_apigatewayv2_api.this[0].api_endpoint : aws_api_gateway_stage.this[0].invoke_url
}

output "stage_arn" {
  description = "Stage ARN for WAF association (REST only)."
  value       = local.http ? null : aws_api_gateway_stage.this[0].arn
}

output "api_name" {
  value = var.name
}

output "stage_name" {
  value = local.http ? "$default" : var.stage_name
}
