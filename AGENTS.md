# Repository Guidelines

## Project Structure & Module Organization
This repository is a small Rust binary crate that translates HTTP requests into API Gateway v2 events for `aws-lambda-rie`. The main implementation lives in `src/main.rs`. CI and release automation live under `.github/workflows/`, and container packaging is defined in `Dockerfile`. Use `README.md` for local usage examples and Docker-based startup flows.

## Build, Test, and Development Commands
Use standard Cargo commands while developing:

- `cargo run` starts the gateway on `127.0.0.1:8080` by default.
- `cargo check` validates the crate quickly without producing a release binary.
- `cargo test` runs the test suite.
- `cargo fmt --all -- --check` verifies Rust formatting.
- `cargo clippy -- -D warnings` treats lint warnings as errors, matching CI.
- `docker build -t aws-lambda-rie-gateway .` builds the container image from source.

If you are working through Codex in this repo, prefix shell commands with `rtk`, for example `rtk cargo test`.

## Coding Style & Naming Conventions
Follow default Rust style with `rustfmt` and 4-space indentation. Use `snake_case` for functions and variables, `CamelCase` for types, and keep helper functions focused on one transformation or I/O step. Prefer clear logging around request translation and upstream Lambda responses.

## Testing Guidelines
There is no dedicated `tests/` directory yet. Add unit tests close to the code for small pure transformations, and add integration tests under `tests/` when behavior spans HTTP input and Lambda response mapping. Run `cargo test`, `cargo fmt --all -- --check`, and `cargo clippy -- -D warnings` before opening a pull request.

## Commit & Pull Request Guidelines
Keep commit subjects short, imperative, and specific, for example `Update deps` or `fix(base64): decode lambda response body`. Pull requests should describe the behavioral change, list the commands used for validation, and link related issues when applicable. Include curl examples or log snippets when a change affects request or response handling.

## Configuration & Runtime Tips
The main runtime settings are `BIND`, `TARGET_URL`, `RESPONSE_TYPE`, and `RUST_LOG`. Example: `RESPONSE_TYPE=proxy TARGET_URL=http://localhost:9000 cargo run`. Keep defaults compatible with local `aws-lambda-rie` usage unless the change explicitly targets Docker deployment.
