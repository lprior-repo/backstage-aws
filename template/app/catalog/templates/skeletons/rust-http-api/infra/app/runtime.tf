# Rust on the provided.al2023 custom runtime; cargo-lambda names the binary bootstrap.
locals {
  api_runtime = {
    runtime     = "provided.al2023"
    handler     = "bootstrap"
    memory_size = 256
  }
}
