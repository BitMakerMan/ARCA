#!/usr/bin/env bash
# Build Arca on Linux, macOS, or Windows (Git Bash/WSL).
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"

cargo build --locked --release "$@"

cat <<'EOF'

Build complete.
  Native binary: target/release/arcad
  Install on Linux: sudo ARCA_BINARY=target/release/arcad ./packaging/linux/install.sh
EOF
