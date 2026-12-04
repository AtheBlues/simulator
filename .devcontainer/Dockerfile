FROM mcr.microsoft.com/devcontainers/base:ubuntu-24.04

ENV BUN_INSTALL=/usr/local

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential \
        ca-certificates \
        curl \
        libssl-dev \
        pkg-config \
        unzip \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL https://bun.com/install | bash -s -- bun-v1.4.5

COPY --from=ghcr.io/astral-sh/uv:0.13.12 /uv /uvx /usr/local/bin/
