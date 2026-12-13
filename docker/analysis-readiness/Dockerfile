# The named codex_runtime context must contain only the already verified pinned archive.
FROM debian@sha256:f9c6a2fd2ddbc23e336b6257a5245e31f996953ef06cd13a59fa0a1df2d5c252 AS runtime
COPY --from=codex_runtime /codex-package-x86_64-unknown-linux-musl.tar.gz /runtime.tar.gz
RUN --network=none echo 'a676f5722aae0d86cbe3764332f08eab1fdd89dc0a300b3ad4ffbf48611fa3e3  /runtime.tar.gz' | sha256sum --check --strict - \
    && mkdir -p /opt/codex \
    && tar --extract --gzip --file=/runtime.tar.gz --directory=/opt/codex --no-same-owner --no-same-permissions \
    && test -f /opt/codex/codex-package.json \
    && test -x /opt/codex/bin/codex \
    && test -x /opt/codex/bin/codex-code-mode-host \
    && test -x /opt/codex/codex-path/rg \
    && test -x /opt/codex/codex-resources/bwrap \
    && chmod -R a-w /opt/codex \
    && rm /runtime.tar.gz

# Compile only the new fixed model-free probe from the closed source context.
FROM rust:1.100.0-bookworm@sha256:ade39a710ef85f3506cffcfec3e8a24ba090badef1dff2fb798f71d878833fea AS build
WORKDIR /build
COPY rust-toolchain.toml ./
COPY backend/Cargo.toml backend/Cargo.lock ./backend/
COPY backend/src ./backend/src
COPY backend/tests ./backend/tests
COPY backend/test-fixtures ./backend/test-fixtures
COPY backend/resources ./backend/resources
COPY runner ./runner
RUN cargo test --release --locked --manifest-path backend/Cargo.toml --all-targets \
    && cargo build --release --locked --manifest-path backend/Cargo.toml --bin d9-flow-analysis-readiness

# Package bytes are immutable; generated state and fixture ownership remain separate.
FROM debian@sha256:f9c6a2fd2ddbc23e336b6257a5245e31f996953ef06cd13a59fa0a1df2d5c252
COPY --from=runtime /opt/codex /opt/codex
COPY --from=build --chmod=0555 /build/backend/target/release/d9-flow-analysis-readiness /worker/d9-flow-analysis-readiness
RUN --network=none mkdir -m 0555 /worker/d9-isolation-config \
    && ln -s /tmp/d9-isolation-state/installation_id /worker/d9-isolation-config/installation_id
COPY --chmod=0444 docker/analysis-readiness/isolation-config.toml /worker/d9-isolation-config/config.toml
RUN --network=none mkdir -p /source && chown 65532:65532 /source && chmod 0755 /source
ENV PATH=/opt/codex/codex-path:/usr/bin:/bin HOME=/tmp/d9-home CODEX_HOME=/tmp/d9-codex LANG=C LC_ALL=C
ARG D9_READINESS_SOURCE_SHA256
LABEL d9.analysis-readiness.protocol="1" \
    d9.analysis-readiness.runtime-version="0.162.1" \
    d9.analysis-readiness.runtime-sha256="a676f5722aae0d86cbe3764332f08eab1fdd89dc0a300b3ad4ffbf48611fa3e3" \
    d9.analysis-readiness.source-sha256="$D9_READINESS_SOURCE_SHA256"
WORKDIR /worker
USER 65532:65532
ENTRYPOINT ["/usr/bin/timeout", "--signal=TERM", "--kill-after=2s"]
CMD ["28s", "/worker/d9-flow-analysis-readiness"]
