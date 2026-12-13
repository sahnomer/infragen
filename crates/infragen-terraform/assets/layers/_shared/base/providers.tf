provider "aws" {
  region = var.region

  # Refuse to run against any other account: a wrong AWS_PROFILE fails fast instead of
  # creating prod resources in dev (or the other way round).
  allowed_account_ids = [var.account_id]

  default_tags {
    tags = var.default_tags
  }
}
