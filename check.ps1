$ErrorActionPreference='Stop'
cargo fmt --check
if ($LASTEXITCODE) { exit $LASTEXITCODE }
cargo clippy --all-targets -- -D warnings
if ($LASTEXITCODE) { exit $LASTEXITCODE }
cargo test
if ($LASTEXITCODE) { exit $LASTEXITCODE }
cargo build
exit $LASTEXITCODE
