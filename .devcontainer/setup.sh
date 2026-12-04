#!/usr/bin/env bash
set -euo pipefail

if ! command -v codex >/dev/null 2>&1; then
    npm install --global @openai/codex
fi

if ! command -v claude >/dev/null 2>&1; then
    npm install --global @anthropic-ai/claude-code
fi

if ! command -v vibe >/dev/null 2>&1; then
    uv tool install --python 3.14 mistral-vibe
fi

uv venv --python 3.11 .venv
uv pip install \
    --python .venv/bin/python \
    --extra-index-url https://download.pytorch.org/whl/cpu \
    -r training/requirements-cpu.txt
