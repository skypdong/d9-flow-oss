# Build and test the browser bundle without copying local configuration.
FROM node:24-bookworm-slim@sha256:dc26ae92c9fb15cf6b1d63e20f0944b2efe0f115b20e00be48fb23fceb061c54 AS frontend-build
WORKDIR /build/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci --ignore-scripts --registry https://registry.npmjs.org
COPY frontend/ ./
RUN npm run test -- --run && npm run build

# Compile and test the same Rust source for the Linux runtime.
FROM rust:1.100.0-bookworm@sha256:ade39a710ef85f3506cffcfec3e8a24ba090badef1dff2fb798f71d878833fea AS backend-build
WORKDIR /build
COPY rust-toolchain.toml ./
WORKDIR /build/backend
COPY backend/Cargo.toml backend/Cargo.lock ./
COPY backend/src ./src
COPY backend/tests ./tests
COPY backend/test-fixtures ./test-fixtures
COPY backend/resources ./resources
COPY runner /build/runner
RUN cargo test --release --locked -- --test-threads=1 && cargo build --release --locked --bin d9-flow-server && mkdir /runtime-data

# Nginx and the API share a network namespace so Rust stays on loopback.
FROM nginxinc/nginx-unprivileged:stable-bookworm@sha256:cd33960e98e93d4d63385790ff7f8f5bf2ca95184c581b7f42ae8aea1139fbfc AS runtime
COPY --from=frontend-build /build/frontend/dist/ /usr/share/nginx/html/
COPY --from=backend-build --chown=101:101 /build/backend/target/release/d9-flow-server /app/d9-flow-server
COPY --from=backend-build --chown=101:101 /runtime-data /var/lib/d9-flow
COPY --from=backend-build /build/runner /app/runner
COPY THIRD_PARTY_SKILLS.md /app/THIRD_PARTY_SKILLS.md
COPY THIRD_PARTY_PROMPTS.md /app/THIRD_PARTY_PROMPTS.md
COPY THIRD_PARTY_PROMPTS.md /usr/share/nginx/html/THIRD_PARTY_PROMPTS.md
COPY docker/nginx.conf /etc/nginx/nginx.conf
COPY --chmod=755 docker/entrypoint.sh /app/entrypoint.sh
ENV D9_API_PORT=5090 \
    D9_FRONTEND_PORT=5180 \
    D9_DATA_DIR=/var/lib/d9-flow \
    D9_RUNNER_BUNDLE_ROOT=/app/runner \
    D9_SIMULATION_ENABLED=false \
    D9_ANALYSIS_ENABLED=false
USER 101:101
EXPOSE 8080
ENTRYPOINT ["/app/entrypoint.sh"]
