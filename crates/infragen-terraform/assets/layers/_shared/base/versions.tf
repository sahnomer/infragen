terraform {
  required_version = ">= 1.10, < 2.0" # 1.10+ for S3 native state locking (use_lockfile)

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 6.0"
    }
  }
}
