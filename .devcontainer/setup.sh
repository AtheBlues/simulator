#!/usr/bin/env bash
set -euo pipefail
export PATH="/home/vscode/.npm-global/bin:/home/vscode/.local/bin:${PATH}"

if ! command -v codex >/dev/null 2>&1; then
    npm install --global --prefix /home/vscode/.npm-global @openai/codex
fi

if ! command -v claude >/dev/null 2>&1; then
    npm install --global --prefix /home/vscode/.npm-global @anthropic-ai/claude-code
fi

if ! command -v vibe >/dev/null 2>&1; then
    uv tool install --python 3.14 mistral-vibe
fi
