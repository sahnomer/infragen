variable "queues" {
  description = "Work queues with dead-letter queues (async-jobs decision)."
  type = map(object({
    visibility_timeout_seconds = number
    max_receive_count          = number
  }))
}
