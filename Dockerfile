# ─────────────────────────────────────────────
# Aeebot — multi-stage Docker build
# ─────────────────────────────────────────────
# Stage 1: build the Rust binary
# Stage 2: minimal runtime image
# ─────────────────────────────────────────────

# ── Builder ──────────────────────────────────
FROM rust:1-bookworm AS builder

WORKDIR /build

# Copy workspace manifests first for dependency caching
COPY Cargo.toml Cargo.lock ./
COPY crates/aeebot-core/Cargo.toml crates/aeebot-core/Cargo.toml
COPY crates/aeebot-agent/Cargo.toml crates/aeebot-agent/Cargo.toml
COPY crates/aeebot-providers/Cargo.toml crates/aeebot-providers/Cargo.toml
COPY crates/aeebot-channels/Cargo.toml crates/aeebot-channels/Cargo.toml
COPY crates/aeebot-cron/Cargo.toml crates/aeebot-cron/Cargo.toml
COPY crates/aeebot-cli/Cargo.toml crates/aeebot-cli/Cargo.toml

# Create stub src files so cargo can resolve the workspace
RUN mkdir -p crates/aeebot-core/src && echo "pub fn stub(){}" > crates/aeebot-core/src/lib.rs && \
    mkdir -p crates/aeebot-agent/src && echo "pub fn stub(){}" > crates/aeebot-agent/src/lib.rs && \
    mkdir -p crates/aeebot-providers/src && echo "pub fn stub(){}" > crates/aeebot-providers/src/lib.rs && \
    mkdir -p crates/aeebot-channels/src && echo "pub fn stub(){}" > crates/aeebot-channels/src/lib.rs && \
    mkdir -p crates/aeebot-cron/src && echo "pub fn stub(){}" > crates/aeebot-cron/src/lib.rs && \
    mkdir -p crates/aeebot-cli/src && echo "fn main(){}" > crates/aeebot-cli/src/main.rs

# Pre-build dependencies (cached unless Cargo.toml/lock change)
RUN cargo build --release --features "telegram,discord,whatsapp,slack,email" 2>/dev/null || true

# Copy full source
COPY crates/ crates/

# Touch all source files to invalidate the stub builds
RUN find crates -name "*.rs" -exec touch {} +

# Build the real binary with all channel features
RUN cargo build --release --features "telegram,discord,whatsapp,slack,email"

# ── Bridge (Node.js) ─────────────────────────
FROM node:20-bookworm-slim AS bridge-builder

WORKDIR /bridge
COPY bridge/package.json bridge/package-lock.json* ./
RUN npm install --ignore-scripts
COPY bridge/ ./
RUN npm run build

# ── Runtime ──────────────────────────────────
FROM debian:bookworm-slim AS runtime

# Install Node.js 20 for the WhatsApp bridge sidecar
RUN apt-get update && \
    apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        git \
        poppler-utils \
        tmux \
        gnupg \
    && mkdir -p /etc/apt/keyrings \
    && curl -fsSL https://deb.nodesource.com/gpgkey/nodesource-repo.gpg.key \
       | gpg --dearmor -o /etc/apt/keyrings/nodesource.gpg \
    && echo "deb [signed-by=/etc/apt/keyrings/nodesource.gpg] https://deb.nodesource.com/node_20.x nodistro main" \
       > /etc/apt/sources.list.d/nodesource.list \
    && apt-get update \
    && apt-get install -y --no-install-recommends nodejs \
    && apt-get purge -y gnupg \
    && apt-get autoremove -y \
    && rm -rf /var/lib/apt/lists/*

# Create aeebot user
RUN useradd -m -s /bin/bash aeebot

# Copy binary from builder
COPY --from=builder /build/target/release/aeebot /usr/local/bin/aeebot

# Copy bundled skills
COPY --from=builder /build/crates/aeebot-agent/skills/ /usr/share/aeebot/skills/

# Copy WhatsApp bridge
COPY --from=bridge-builder /bridge/dist/ /usr/share/aeebot/bridge/dist/
COPY --from=bridge-builder /bridge/node_modules/ /usr/share/aeebot/bridge/node_modules/
COPY --from=bridge-builder /bridge/package.json /usr/share/aeebot/bridge/package.json

# Create config and workspace directories
RUN mkdir -p /home/aeebot/.aeebot /home/aeebot/workspace && \
    chown -R aeebot:aeebot /home/aeebot

USER aeebot
WORKDIR /home/aeebot

# Gateway default port + bridge WS port
EXPOSE 18790 3001

ENTRYPOINT ["aeebot"]
CMD ["status"]
