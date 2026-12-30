#!/usr/bin/env bash
# Ativa os hooks versionados em .githooks (idempotente).
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
chmod +x .githooks/pre-commit
git config core.hooksPath .githooks
echo "hooks ativos: core.hooksPath=$(git config core.hooksPath)"
