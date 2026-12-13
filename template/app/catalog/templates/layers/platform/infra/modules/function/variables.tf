variable "name" {
  description = "Function name: <service>-<stage>-<function>."
  type        = string

  validation {
    condition     = can(regex("^[a-z][a-z0-9-]{2,63}$", var.name)) && length(var.name) <= 64
    error_message = "name must be 3-64 lowercase letters, digits and hyphens."
  }
}

variable "description" {
  description = "Function description."
  type        = string
  default     = ""
}

variable "runtime" {
  description = "Lambda runtime, e.g. provided.al2023, python3.13, nodejs22.x."
  type        = string

  validation {
    condition     = contains(["provided.al2023", "python3.12", "python3.13", "nodejs20.x", "nodejs22.x"], var.runtime)
    error_message = "runtime must be a platform-supported runtime: provided.al2023, python3.12, python3.13, nodejs20.x or nodejs22.x."
  }
}

variable "handler" {
  description = "Handler; custom runtimes use bootstrap."
  type        = string
  default     = "bootstrap"
}

variable "architecture" {
  description = "Instruction set. arm64 (Graviton) is the platform default: cheaper and faster for most workloads."
  type        = string
  default     = "arm64"

  validation {
    condition     = contains(["arm64", "x86_64"], var.architecture)
    error_message = "architecture must be arm64 or x86_64."
  }
}

variable "package_path" {
  description = "Zip built by `make package`."
  type        = string
}

variable "memory_size" {
  description = "Memory in MB; CPU scales with it."
  type        = number
  default     = 256

  validation {
    condition     = var.memory_size >= 128 && var.memory_size <= 10240
    error_message = "memory_size must be between 128 and 10240 MB."
  }
}

variable "timeout" {
  description = "Timeout in seconds."
  type        = number
  default     = 10

  validation {
    condition     = var.timeout >= 1 && var.timeout <= 900
    error_message = "timeout must be between 1 and 900 seconds."
  }
}

variable "reserved_concurrent_executions" {
  description = "Reserved concurrency; -1 leaves the function unreserved."
  type        = number
  default     = -1
}

variable "environment_variables" {
  description = "Non-secret configuration. Read secrets at runtime from Secrets Manager under <service>/."
  type        = map(string)
  default     = {}
}

variable "policy_statements" {
  description = "Extra IAM statements for the function role (still capped by the permissions boundary)."
  type        = any
  default     = {}
}

variable "allowed_triggers" {
  description = "Services allowed to invoke the live alias."
  type        = any
  default     = {}
}

variable "event_source_mapping" {
  description = "Event source mappings attached to the live alias."
  type        = any
  default     = {}
}

variable "permissions_boundary_arn" {
  description = "Workload boundary created by infra/bootstrap; required on every role."
  type        = string

  validation {
    condition     = can(regex("^arn:aws[a-z-]*:iam::[0-9]{12}:policy/.+-boundary$", var.permissions_boundary_arn))
    error_message = "permissions_boundary_arn must be the <service>-<environment>-boundary policy ARN."
  }
}

variable "log_retention_days" {
  description = "CloudWatch Logs retention."
  type        = number
  default     = 30
}

variable "log_level" {
  description = "Application log level for Lambda's JSON log format."
  type        = string
  default     = "INFO"

  validation {
    condition     = contains(["TRACE", "DEBUG", "INFO", "WARN", "ERROR", "FATAL"], var.log_level)
    error_message = "log_level must be TRACE, DEBUG, INFO, WARN, ERROR or FATAL."
  }
}

variable "alarm_actions" {
  description = "SNS topics notified by the function's alarms."
  type        = list(string)
  default     = []
}

variable "tags" {
  description = "Tags for the function and its role."
  type        = map(string)
  default     = {}
}
